package org.soulbeet.app.ui

import android.provider.Settings
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.activity.ComponentDialog
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.test.swipe
import androidx.compose.ui.test.swipeUp
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.time.Duration
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlin.math.abs
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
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
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppUiState
import org.soulbeet.app.AskedOfImports
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.data.ImportWay
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchPickerUiState
import org.soulbeet.app.data.TransferImportController
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.TransferRequest
import org.soulbeet.app.data.key
import org.soulbeet.app.data.withLibraryImports
import org.soulbeet.app.driftwoodCodes
import org.soulbeet.app.edition
import org.soulbeet.app.failedSong
import org.soulbeet.app.importCard
import org.soulbeet.app.importSong
import org.soulbeet.app.libraryImports
import org.soulbeet.app.matches
import org.soulbeet.app.openSongs
import org.soulbeet.app.recording
import org.soulbeet.app.theme.BeetBorderSubtle
import org.soulbeet.app.theme.BeetSurface
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.app.waitingGroup
import org.soulbeet.core.FfiCheckOffer
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiDiagnosisAttempt
import org.soulbeet.core.FfiDiagnosisEvent
import org.soulbeet.core.FfiDiagnosisFailure
import org.soulbeet.core.FfiDiagnosisSearch
import org.soulbeet.core.FfiDiagnosisStage
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiImportCard
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportReason
import org.soulbeet.core.FfiImportTags
import org.soulbeet.core.FfiLibraryCheck
import org.soulbeet.core.FfiLookEnd
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiNotListed
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiRejectedFile
import org.soulbeet.core.FfiRejectedFor
import org.soulbeet.core.FfiRetryAdvice
import org.soulbeet.core.FfiSongResult
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferDetails
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferNote
import org.soulbeet.core.FfiTransferProblem
import org.soulbeet.core.FfiTransferRefusal
import org.soulbeet.core.FfiTransferResult
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.corebindings.CoreClient

internal val noTransferDetails = FfiTransferDetails(
    results = emptyList(), service = null, sources = emptyList(), sizeBytes = 0uL, speedBps = 0.0,
    file = null, keptIn = null, output = null, lastCheck = null, jobId = null,
)

/** SOULBEET_SCREENSHOT_DIR saves the sheet and its review. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class TransfersSheetTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val state = mutableStateOf(AppUiState())
    private val asked = mutableListOf<String>()
    private val askedOfImports = mutableListOf<String>()
    private var imports: TransferImportController? = null
    private val diagnosis = CompletableDeferred<Result<FfiDiagnosis>>()
    private val names = listOf("Cold Frame", "Greenhouse Radio", "Moth Lantern", "Wisteria")
    private val files = names.mapIndexed { nth, name -> "0${nth + 1} $name.flac" }

    private fun item(
        title: String,
        artist: String,
        state: FfiTransferState,
        batch: String? = null,
        progress: Double = 100.0,
    ) = FfiTransferItem(
        id = title, item = "$title.flac", source = "peer", backend = "slskd",
        batchId = batch, batchLabel = batch, title = title, artist = artist, state = state,
        progress = progress, speedBps = 0.0, sizeBytes = 1000uL,
        transferredBytes = 1000uL, error = "raw words", skipReason = null, candidateCount = null,
        canCancel = state == FfiTransferState.QUEUED || state == FfiTransferState.DOWNLOADING,
        needsAttention = state == FfiTransferState.NEEDS_MATCH || state == FfiTransferState.FAILED,
        isActive = state in listOf(
            FfiTransferState.QUEUED, FfiTransferState.DOWNLOADING, FfiTransferState.WAITING,
            FfiTransferState.ORGANIZING, FfiTransferState.ADDING,
        ),
        problem = null, menu = emptyList(), importSent = false, isChecking = false, details = null,
    )

    private fun group(
        title: String,
        section: FfiTransferSection,
        vararg items: FfiTransferItem,
        notes: List<FfiTransferNote> = emptyList(),
        percent: Int = 100,
        kept: FfiTransferItem? = items.firstOrNull { it.state == FfiTransferState.NEEDS_MATCH },
        removable: List<String> = emptyList(),
        details: FfiTransferDetails = noTransferDetails,
        lossyService: String? = null,
        check: FfiLibraryCheck? = null,
    ) = FfiTransferGroup(
        groupId = title, batchId = title, isAlbum = items.size > 1, title = title, artist = items.first().artist,
        section = section, notes = notes, percent = percent.toUByte(), items = items.toList(),
        activeCount = items.count { it.isActive }.toUInt(),
        needsAttentionCount = items.count { it.needsAttention }.toUInt(),
        completedCount = items.count { it.state == FfiTransferState.IN_LIBRARY }.toUInt(),
        keptItem = kept?.item, importSent = false, lossyService = lossyService, removable = removable,
        ending = items.first().state.takeIf { section == FfiTransferSection.COMPLETED }, check = check,
        main = when {
            section == FfiTransferSection.NEEDS_ATTENTION ->
                FfiTransferAction.CHECK_LIBRARY.takeIf { check != null && check.offer <= FfiCheckOffer.RUNNING }
            section >= FfiTransferSection.IN_PROGRESS -> null
            kept == null -> FfiTransferAction.REMOVE_FROM_LIST.takeIf { removable.isNotEmpty() }
            section == FfiTransferSection.FAILED -> FfiTransferAction.TRY_AGAIN
            else -> FfiTransferAction.CHOOSE_MATCH
        },
        menu = if (section >= FfiTransferSection.IN_PROGRESS) emptyList() else listOfNotNull(
            when {
                kept == null -> null
                section == FfiTransferSection.FAILED -> FfiTransferAction.CHOOSE_MATCH
                else -> FfiTransferAction.MATCH_AGAIN
            },
            FfiTransferAction.CURRENT_TAGS.takeIf { kept != null },
            FfiTransferAction.STOP_DOWNLOADS.takeIf { items.any { it.canCancel } },
            FfiTransferAction.DETAILS,
            FfiTransferAction.DISCARD.takeIf { kept != null },
        ),
        opensDetails = items.size == 1 && section >= FfiTransferSection.IN_PROGRESS,
        details = details,
    )

    private val nightGarden = group(
        "Night Garden", FfiTransferSection.NEEDS_MATCH,
        *names.map { item(it, "Hollow Pines", FfiTransferState.NEEDS_MATCH, "Night Garden") }.toTypedArray(),
    )
    private val lowWater = item("Low Water", "Tidal Glass", FfiTransferState.FAILED).let {
        group(
            "Low Water", FfiTransferSection.FAILED, it,
            notes = listOf(FfiTransferNote.Problem(FfiTransferProblem.NOT_ADDED)), kept = it,
        )
    }
    private val glasshouse = group(
        "Glasshouse", FfiTransferSection.FAILED, item("Glasshouse", "Mira Vale", FfiTransferState.FAILED),
        notes = listOf(FfiTransferNote.Problem(FfiTransferProblem.SOURCE_OFFLINE)), removable = listOf("Glasshouse.flac"),
    )
    private val quietAntenna = group(
        "Quiet Antenna", FfiTransferSection.IN_PROGRESS,
        item("Quiet Antenna", "Senders", FfiTransferState.DOWNLOADING, progress = 62.0),
        notes = listOf(FfiTransferNote.Downloading(62u)), percent = 62,
    )
    private val copperSeason = group(
        "Copper Season", FfiTransferSection.IN_PROGRESS,
        item("Brass Orchard", "Marrow Choir", FfiTransferState.IN_LIBRARY, "Copper Season"),
        item("Kiln Weather", "Marrow Choir", FfiTransferState.DOWNLOADING, "Copper Season", progress = 44.0),
        item("Low Furnace", "Marrow Choir", FfiTransferState.QUEUED, "Copper Season", progress = 0.0),
        notes = listOf(FfiTransferNote.Downloading(48u)), percent = 48,
    )
    private val paperLanterns = group(
        "Paper Lanterns", FfiTransferSection.COMPLETED,
        item("Paper Lanterns", "Static Harbor", FfiTransferState.IN_LIBRARY),
    )
    private val nightSwim = group(
        "Night Swim", FfiTransferSection.COMPLETED, item("Night Swim", "Tidal Glass", FfiTransferState.CANCELLED),
    )

    private fun over(title: String, artist: String, state: FfiTransferState) =
        group(title, FfiTransferSection.COMPLETED, item(title, artist, state))

    private fun missing(
        title: String,
        artist: String,
        offer: FfiCheckOffer = FfiCheckOffer.READY,
        ended: FfiLookEnd? = null,
        notes: List<FfiTransferNote> = emptyList(),
    ) = group(
        title, FfiTransferSection.NEEDS_ATTENTION, item(title, artist, FfiTransferState.NEEDS_ATTENTION),
        notes = notes, removable = listOf("$title.flac"),
        check = FfiLibraryCheck(missing = 1u, items = listOf("$title.flac"), offer = offer, ended = ended),
    )

    /** One song misses, and every other word a song can say is there once. */
    private fun mixedAlbum(offer: FfiCheckOffer = FfiCheckOffer.READY) = group(
        "Copper Season", FfiTransferSection.NEEDS_ATTENTION,
        item("Brass Orchard", "Marrow Choir", FfiTransferState.NEEDS_ATTENTION),
        item("Kiln Weather", "Marrow Choir", FfiTransferState.IN_LIBRARY),
        item("Low Furnace", "Marrow Choir", FfiTransferState.ALREADY_IN_LIBRARY),
        item("Salt Lamp", "Marrow Choir", FfiTransferState.DOWNLOADING, progress = 44.0),
        item("Clay Pigeon", "Marrow Choir", FfiTransferState.ADDING),
        item("Slow Kiln", "Marrow Choir", FfiTransferState.CANCELLED),
        item("Ash Window", "Marrow Choir", FfiTransferState.FAILED).copy(
            problem = FfiTransferProblem.SOURCE_OFFLINE,
            menu = listOf(FfiTransferAction.DETAILS, FfiTransferAction.REMOVE_FROM_LIST),
            details = noTransferDetails.copy(
                results = listOf(
                    FfiTransferResult(
                        FfiSongResult.Problem(FfiTransferProblem.SOURCE_OFFLINE, "peer went away"),
                        listOf("Ash Window"),
                    ),
                ),
            ),
        ),
        notes = listOf(
            FfiTransferNote.NeedAttention(1u), FfiTransferNote.AlreadyIn(2u), FfiTransferNote.StillDownloading(1u),
            FfiTransferNote.AddingSongs(1u), FfiTransferNote.Cancelled(1u), FfiTransferNote.FailedSongs(1u),
        ),
        check = FfiLibraryCheck(missing = 1u, items = listOf("Brass Orchard.flac"), offer = offer, ended = null),
    )

    private val lanternRoad =
        waitingGroup("job-1", FfiPickTarget.Song("Lantern Road (Live at the Old Mill)", "Mira Vale", null, null, 231u, null, null, null))
    private val driftwood = waitingGroup("job-2", driftwoodCodes)

    private fun listing(vararg groups: FfiTransferGroup): AppUiState {
        val items = groups.flatMap { it.items }
        return AppUiState(
            transferSnapshot = FfiTransferSnapshot(
                connected = true, freshness = FfiFreshness.LIVE, items = items, groups = groups.toList(),
                history = groups.filter { it.section == FfiTransferSection.COMPLETED }
                    .flatMap { group -> group.items.map { it.item } },
                activeCount = 0u, needsAttentionCount = items.count { it.needsAttention }.toUInt(),
            ),
        )
    }

    @Composable
    private fun Sheet() {
        SoulbeetTheme {
            TransfersSheet(
                state = state.value,
                onDismiss = { asked += "close" },
                onStopTransfers = { items -> asked += "stop ${items.map { it.title }}" },
                onClearHistory = { asked += "clear $it" },
                onDismissTransfers = { asked += "dismiss $it" },
                onReviewDiscard = { item, title -> asked += "review $item $title" },
                onCheckDiscardAgain = { asked += "check" },
                onConfirmDiscard = { asked += "confirm" },
                onCloseDiscardReview = {
                    asked += "keep"
                    state.value = state.value.copy(discardReview = null)
                },
                onFindMatches = {
                    asked += "match $it"
                    imports?.findMatches(it)
                },
                onCheckLibrary = { asked += "look $it" },
                onPickSource = { asked += "pick ${it.jobId}" },
                onAskAgain = { asked += "again ${it.jobId}" },
                onDismissWaiting = { asked += "forget ${it.jobId}" },
                onCloseMatchPicker = { asked += "hide $it" },
                onEditMatchDraft = { item, change ->
                    val pickers = state.value.matchPickers
                    val picker = pickers.getValue(item)
                    val changed = picker.copy(draft = picker.draft?.let(change))
                    state.value = state.value.copy(matchPickers = pickers + (item to changed))
                },
                onResolveImportChoice = { item, choice ->
                    asked += "import $item $choice"
                    imports?.import(item, choice)
                },
                importActions = AskedOfImports(askedOfImports),
                onDiagnose = { jobId ->
                    asked += "diagnose $jobId"
                    diagnosis.await()
                },
            )
        }
    }

    private fun show(vararg groups: FfiTransferGroup, byTouch: Boolean = false) {
        // Buttons take focus for a keyboard or a remote only.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(byTouch)
        state.value = listing(*groups)
        compose.setContent {
            Sheet()
        }
        compose.focusSheet()
    }

    /** As long as a listener needs to read what came, moved or became other words. */
    private fun pause() {
        holdEnds()
        ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        compose.waitForIdle()
    }

    private fun SemanticsNodeInteraction.press(): SemanticsNodeInteraction {
        pause()
        return performClick()
    }

    private fun review(step: DiscardStep) {
        compose.runOnIdle {
            state.value = state.value.copy(
                discardReview = DiscardReviewUiState("Cold Frame.flac", "Night Garden", step),
            )
        }
        compose.focusSheet()
    }

    /** Where another colour starts among [size] pixels, in dp. */
    private fun edges(size: Int, colorAt: (Int) -> Int): List<Float> =
        (1 until size).filter { colorAt(it) != colorAt(it - 1) }.map { it / 2f }

    /** What the card of [title] shows is 14 dp from its edge on every side, and its button 14 dp below its row. */
    private fun assertOneMargin(title: String, button: String? = null) {
        val name = compose.onNodeWithText(title, useUnmergedTree = true).performScrollTo().getUnclippedBoundsInRoot()
        val sheet = compose.drawScreen()
        // Beside the icon in the tile, before its round corner.
        val down = edges(sheet.height) { sheet.getPixel(2 * (20 + 14 + 34), it) }
        val tileBottom = down.first { it > name.bottom.value }
        val (cardTop, _, tileTop) = down.filter { it < tileBottom }.takeLast(3)
        val across = edges(sheet.width) { sheet.getPixel(it, (2 * tileTop).toInt() + 20) }
        // Three lines are higher than the tile, which is in their middle.
        assertEquals("above $title", 14f, minOf(tileTop, name.top.value) - cardTop, 0f)
        assertEquals("tile of $title", 44f, tileBottom - tileTop, 0f)
        assertEquals("left of $title", 14f, across[2] - across[0], 0f)
        val next = if (button == null) {
            down.filter { it > tileBottom }[1]
        } else {
            val bounds = compose.onNodeWithText(button).getUnclippedBoundsInRoot()
            assertEquals("left of the button of $title", 14f, bounds.left.value - across.first(), 0f)
            assertEquals("right of the button of $title", 14f, across.last() - bounds.right.value, 0f)
            val cardBottom = down.filter { it > bounds.bottom.value }[1]
            assertEquals("below the button of $title", 14f, cardBottom - bounds.bottom.value, 0f)
            bounds.top.value
        }
        assertEquals("above and below the tile of $title", tileTop - cardTop, next - tileBottom, 0.5f)
    }

    private fun assertOneMarginOnEveryCard(match: String, remove: String) {
        val single = item("Low Water", "Tidal Glass", FfiTransferState.NEEDS_MATCH)
        // Without an artist the ring, or what turns in its place, is the highest thing in the row.
        val loading = item("Salt Lamp", "", FfiTransferState.DOWNLOADING)
        val adding = item("Kiln Weather", "", FfiTransferState.ORGANIZING)
        val cards = listOf(
            nightGarden to match,
            group("Low Water", FfiTransferSection.NEEDS_MATCH, single) to match,
            glasshouse to remove,
            quietAntenna to null,
            group(
                "Salt Lamp", FfiTransferSection.IN_PROGRESS, loading,
                notes = listOf(FfiTransferNote.Downloading(71u)), percent = 71,
            ) to null,
            group("Kiln Weather", FfiTransferSection.IN_PROGRESS, adding, notes = listOf(FfiTransferNote.Adding)) to null,
            paperLanterns to null,
        )
        show(*cards.map { it.first }.toTypedArray())
        for ((group, button) in cards) {
            compose.runOnIdle { state.value = listing(group) }
            assertOneMargin(group.title, button)
        }
    }

    /** What moved can be pressed again. */
    private fun holdEnds() {
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(500)
    }

    private fun loading(title: String, percent: Int = 40) = group(
        title, FfiTransferSection.IN_PROGRESS, item(title, "Senders", FfiTransferState.DOWNLOADING),
        notes = listOf(FfiTransferNote.Downloading(percent.toUByte())), percent = percent,
    )

    private fun failed(title: String) = group(
        title, FfiTransferSection.FAILED, item(title, "Mira Vale", FfiTransferState.FAILED),
        notes = listOf(FfiTransferNote.Problem(FfiTransferProblem.SOURCE_OFFLINE)), removable = listOf("$title.flac"),
    )

    /** More than the screen shows. */
    private fun many(row: (String) -> FfiTransferGroup) = (1..12).map { row("Quiet Antenna $it") }.toTypedArray()

    /** The end of the list stands on the lower edge of the sheet, whatever comes or goes. */
    private fun toTheEnd() {
        holdEnds()
        onSheet().performTouchInput { swipeUp() }
        holdEnds()
    }

    private fun ringOf(title: String) = compose.onNodeWithContentDescription("Cancel download: $title")

    private fun onSheet() = compose.onNode(isRoot() and hasAnyDescendant(hasText("Transfers")))

    private fun placeOf(shown: SemanticsNodeInteraction): Offset = shown.fetchSemanticsNode().boundsInRoot.center

    /** What a finger asks for at this place of the screen, whatever stands there. */
    private fun press(place: Offset): List<String> {
        asked.clear()
        onSheet().performTouchInput { click(place) }
        compose.waitForIdle()
        return asked.toList()
    }

    /** Once the list is [now], a finger on its way to [place] works nothing. Later it does [what] stands there. */
    private fun assertHeldAt(place: Offset, now: AppUiState, what: String) {
        compose.runOnIdle { state.value = now }
        assertEquals(emptyList<String>(), press(place))
        holdEnds()
        assertEquals(listOf(what), press(place))
    }

    private fun picker(state: MatchPickerUiState, item: String = "Cold Frame.flac", isHeld: Boolean = false) {
        compose.runOnIdle { this.state.value = this.state.value.copy(matchPickers = mapOf(item to state)) }
        if (!isHeld) holdEnds()
    }

    private fun bounds(text: String) =
        compose.onNodeWithText(text, useUnmergedTree = true).performScrollTo().getUnclippedBoundsInRoot()

    private val editions =
        matches(edition("r1"), edition("r2", disambig = "Tour CD", matched = 3, difference = "Year and track list differ"))

    private fun opened(found: FfiMatchChoices, change: (MatchDraft) -> MatchDraft = { it }) =
        MatchPickerUiState(change(MatchDraft.of(found)), isOpen = true)

    private fun tops(vararg texts: String) =
        texts.map { compose.onNodeWithText(it).fetchSemanticsNode().positionInRoot.y }

    @Test
    fun everyDownloadIsUnderOneHeadingInTheOrderOfTheOtherClients() {
        show(nightGarden, lowWater, quietAntenna, paperLanterns, nightSwim)
        compose.saveScreen("transfers-mixed")
        val order = tops(
            "Needs a match", "Night Garden", "Failed", "Low Water", "In progress", "Quiet Antenna",
            "Completed", "Paper Lanterns", "Night Swim",
        )
        assertEquals(order.sorted(), order)
        for (line in listOf("Could not be added to your library", "Downloading 62%", "In library", "Cancelled")) {
            compose.onNodeWithText(line).performScrollTo().assertIsDisplayed()
        }
        compose.onNodeWithText("raw words", substring = true).assertDoesNotExist()
    }

    @Test
    fun whatWaitsForASourceIsAboveEverythingAndOffersTheChoice() {
        show(lanternRoad, driftwood, nightGarden, quietAntenna, paperLanterns)
        compose.saveScreen("source")
        val order = tops("Needs a source", "Lantern Road (Live at the Old Mill)", "Driftwood Codes", "Needs a match")
        assertEquals(order.sorted(), order)
        compose.onNodeWithText("Pick where to download this song from.", substring = true).assertIsDisplayed()
        compose.onNodeWithText("0 tracks", substring = true).assertDoesNotExist()

        compose.onNodeWithContentDescription("Pick source: Driftwood Codes").assertHeightIsAtLeast(48.dp).performClick()
        for ((label, asks) in listOf("Try again" to "again job-1", "Remove from list" to "forget job-1")) {
            compose.onNodeWithContentDescription("More options for Lantern Road (Live at the Old Mill)").performClick()
            compose.focusSheet()
            compose.saveScreen("source-menu")
            compose.onNodeWithText(label).performClick()
            compose.runOnIdle { assertEquals(asks, asked.last()) }
        }
        compose.runOnIdle { assertEquals("pick job-2", asked.first()) }
    }

    @Test
    fun theDetailsOfWhatWaitsForASourceOpen() {
        show(lanternRoad)
        compose.onNodeWithContentDescription("More options for Lantern Road (Live at the Old Mill)").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        compose.saveScreen("source-details")
        compose.runOnIdle { assertEquals("only what the server knows of it", listOf("diagnose job-1"), asked) }
    }

    /** As many taps as one likes on the choice of the last row do nothing to the row that takes its place. */
    @Test
    fun aTapOnAChoiceNeverMeetsTheNextOne() {
        val saltChoir = waitingGroup("job-1", FfiPickTarget.Song("Salt Choir", "Nora Vance", null, null, null, null, null, null))
        show(saltChoir, driftwood, byTouch = true)
        val place = placeOf(compose.onNodeWithContentDescription("Pick source: Driftwood Codes"))
        assertEquals(listOf("pick job-2"), press(place))
        assertHeldAt(place, listing(saltChoir), "pick job-1")
    }

    private fun assertChoiceIsWhole(button: String, name: String) {
        show(lanternRoad, driftwood, quietAntenna, byTouch = true)
        compose.saveScreen("source-$name")
        for (choice in listOf(lanternRoad, driftwood)) {
            compose.onNodeWithContentDescription("$button: ${choice.title}").performScrollTo().assertHeightIsAtLeast(48.dp)
        }
    }

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun germanChoicesStayWhole() = assertChoiceIsWhole("Quelle wählen", "de-390")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun russianChoicesStayWhole() = assertChoiceIsWhole("Выбрать источник", "ru-390")

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun choicesStayWholeOnANarrowPhone() = assertChoiceIsWhole("Pick source", "en-320")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun germanChoicesStayWholeOnANarrowPhone() = assertChoiceIsWhole("Quelle wählen", "de-320")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun russianChoicesStayWholeOnANarrowPhone() = assertChoiceIsWhole("Выбрать источник", "ru-320")

    @Test
    fun clearHistoryTakesWhatIsUnderCompletedAndNothingElse() {
        show(nightGarden, paperLanterns)
        compose.saveScreen("transfers")
        compose.onNodeWithText("4 tracks").assertIsDisplayed()
        compose.onNodeWithText("Clear history").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        compose.runOnIdle { assertEquals(listOf("clear [Paper Lanterns.flac]"), asked) }
    }

    @Test
    fun aHalfFinishedAlbumStaysWholeInItsOwnCard() {
        val album = group(
            "Night Garden", FfiTransferSection.NEEDS_MATCH,
            item(names[0], "Hollow Pines", FfiTransferState.NEEDS_MATCH, "Night Garden"),
            item(names[1], "Hollow Pines", FfiTransferState.IN_LIBRARY, "Night Garden"),
            item(names[2], "Hollow Pines", FfiTransferState.CANCELLED, "Night Garden"),
            notes = listOf(FfiTransferNote.AlreadyIn(1u)),
        )
        show(album)
        compose.saveScreen("transfers-partial")
        compose.onNodeWithText("1 already in your library").assertIsDisplayed()
        compose.onNodeWithText("Completed").assertDoesNotExist()
        compose.onNodeWithText("Clear history").assertDoesNotExist()
        compose.onNodeWithText(names[0]).assertDoesNotExist()
        compose.onNodeWithText("Night Garden").performClick()
        compose.saveScreen("transfers-songs")
        names.take(3).forEach { compose.onNodeWithText(it).performScrollTo().assertIsDisplayed() }
        compose.onNodeWithText("In library").assertIsDisplayed()
    }

    @Test
    fun withoutHistoryThereIsNothingToClear() {
        show(nightGarden, glasshouse)
        compose.saveScreen("transfers-failed")
        compose.onNodeWithText("Clear history").assertDoesNotExist()
        compose.onNodeWithText("The source went offline").assertIsDisplayed()
        compose.onNodeWithText("Remove from list").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(listOf("dismiss [Glasshouse.flac]"), asked) }
    }

    @Test
    fun aSongTheLibraryDoesNotShowIsLookedForAgainAndSaysHowThatWent() {
        show(nightGarden, missing("Harbor Light", "Static Harbor"), glasshouse, paperLanterns)
        compose.saveScreen("library-missed")
        val order = tops("Needs a match", "Needs attention", "Harbor Light", "Failed", "Completed")
        assertEquals(order.sorted(), order)
        compose.onNodeWithText("This song was imported", substring = true).assertExists()
        compose.onNodeWithText("Discard downloaded files…").assertDoesNotExist()
        val button = compose.onNodeWithText("Check library again").performScrollTo()
        val rest = button.assertHeightIsAtLeast(48.dp).getUnclippedBoundsInRoot()
        button.performClick()
        compose.runOnIdle { assertEquals(listOf("look [Harbor Light.flac]"), asked) }

        for (offer in listOf(FfiCheckOffer.ASKED, FfiCheckOffer.RUNNING)) {
            compose.runOnIdle {
                state.value = listing(
                    nightGarden, missing("Harbor Light", "Static Harbor", offer), glasshouse, paperLanterns,
                )
            }
            val busy = compose.onNodeWithText("Checking library…").performScrollTo()
            assertEquals(rest.height.value, busy.getUnclippedBoundsInRoot().height.value, 0f)
            assertEquals(rest.width.value, busy.getUnclippedBoundsInRoot().width.value, 0f)
            busy.performClick()
        }
        compose.saveScreen("library-checking")
        compose.runOnIdle { assertEquals(1, asked.size) }

        for ((ended, words) in listOf(
            FfiLookEnd.NOT_THERE to "Checked again. Not there yet.",
            FfiLookEnd.NO_ANSWER to "Your library didn’t answer. Try again later.",
            FfiLookEnd.FAILED to "Something went wrong. Try again.",
        )) {
            compose.runOnIdle {
                state.value = listing(
                    nightGarden, missing("Harbor Light", "Static Harbor", ended = ended), glasshouse, paperLanterns,
                )
            }
            val word = compose.onNodeWithText(words).performScrollTo().getUnclippedBoundsInRoot()
            compose.saveScreen("library-${ended.name.lowercase().replace('_', '-')}")
            val above = compose.onNodeWithText("Check library again").getUnclippedBoundsInRoot()
            assertEquals(10f, (word.top - above.bottom).value, 0.5f)
        }
    }

    @Test
    fun aRefusedLookSaysWhyUnderItsButton() {
        val miss = missing("Harbor Light", "Static Harbor", ended = FfiLookEnd.NOT_THERE)
        show(miss)
        val refusal = TransferRefusal(TransferRequest.CHECK_LIBRARY, "Could not reach the server.")
        compose.runOnIdle {
            state.value = state.value.copy(transferRefusals = mapOf("Harbor Light.flac" to refusal))
        }
        compose.onNodeWithText(refusal.reason).assertIsDisplayed()
        compose.onNodeWithText("Checked again. Not there yet.").assertDoesNotExist()
    }

    @Test
    fun whereNothingCanLookAgainTheRowSaysSoWithoutAButton() {
        show(
            missing(
                "Harbor Light", "Static Harbor", FfiCheckOffer.NEEDS_UPDATE,
                notes = listOf(FfiTransferNote.CheckNeedsUpdate),
            ),
            missing("Pale Signal", "Senders", FfiCheckOffer.GONE, notes = listOf(FfiTransferNote.CheckGone)),
        )
        compose.saveScreen("library-no-check")
        compose.onNodeWithText("Check library again").assertDoesNotExist()
        for (title in listOf("Harbor Light", "Pale Signal")) {
            compose.onNodeWithContentDescription("More options for $title").assertIsDisplayed()
        }
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        for (words in listOf(R.string.downloads_check_needs_update, R.string.downloads_check_gone)) {
            compose.onNodeWithText(context.getString(words)).assertIsDisplayed()
        }
    }

    @Test
    fun whatIsOverSaysWhetherTheLibraryShowsIt() {
        show(
            paperLanterns,
            over("Hollow Coast", "Mira Vale", FfiTransferState.ALREADY_IN_LIBRARY),
            over("Tin Roof", "Fen", FfiTransferState.IMPORTED),
            nightSwim,
            byTouch = true,
        )
        compose.saveScreen("library-endings")
        for ((title, words) in listOf(
            "Paper Lanterns" to "In library", "Hollow Coast" to "Already in library",
            "Tin Roof" to "Imported", "Night Swim" to "Cancelled",
        )) {
            // Beside the name, and as far from the edge of the card as the tile.
            val (name, word) = bounds(title) to bounds(words)
            assertTrue("$title $words", word.left > name.right && word.top < name.bottom)
            assertEquals(words, 390f - 20f - 14f, word.right.value, 0.5f)
        }
    }

    @Test
    fun aLineInACardIsAsWideAsWhatStandsAboveIt() {
        /** Where the lines across the cards start and end, in dp. */
        fun lines(): Set<Pair<Float, Float>> {
            val sheet = compose.drawScreen()
            val line = BeetBorderSubtle.compositeOver(BeetSurface).toArgb()
            fun isLine(pixel: Int) = listOf(0, 8, 16).all { abs((pixel shr it and 255) - (line shr it and 255)) <= 1 }
            return (0 until sheet.height).mapNotNull { y ->
                var longest = 0 to 0
                var start = 0
                for (x in 0..sheet.width) {
                    if (x < sheet.width && isLine(sheet.getPixel(x, y))) continue
                    if (x - start > longest.second - longest.first) longest = start to x
                    start = x + 1
                }
                longest.takeIf { (from, to) -> to - from > 300 }?.let { (from, to) -> from / 2f to to / 2f }
            }.toSet()
        }
        val album = group(
            "Copper Season", FfiTransferSection.COMPLETED,
            item("Kiln Weather", "Marrow Choir", FfiTransferState.IN_LIBRARY),
            item("Low Furnace", "Marrow Choir", FfiTransferState.IN_LIBRARY),
        )
        show(album, paperLanterns)
        compose.onNodeWithText("Copper Season").performClick()
        val inner = 34f to 390f - 34f
        assertTrue("${lines()}", inner in lines())
        // Beside it only the round ends of the borders of the card.
        assertTrue("${lines()}", lines().all { it == inner || it.first > 20f })
    }

    @Test
    fun aSongInAnAlbumSaysThatItWasThereAsARowOfItsOwnDoes() {
        fun tone() = layoutOf(compose.onNodeWithText("Already in library", useUnmergedTree = true).fetchSemanticsNode())
            .layoutInput.style.color
        show(over("Hollow Coast", "Mira Vale", FfiTransferState.ALREADY_IN_LIBRARY))
        val ofRow = tone()
        compose.runOnIdle { state.value = listing(mixedAlbum()) }
        holdEnds()
        compose.onNodeWithText("Copper Season").performClick()
        assertEquals(ofRow, tone())
    }

    /** Large letters bring words under the title, and there under its icon, before they break inside one. */
    private fun assertNoWordIsBroken(language: String) {
        fun step(state: FfiTransferState, note: FfiTransferNote) =
            group("$state", FfiTransferSection.IN_PROGRESS, item("Salt Lamp", "Fen", state), notes = listOf(note))
                .copy(title = "Salt Lamp")
        fun ended(state: FfiTransferState) = over("Tin Roof $state", "Fen", state).copy(title = "Tin Roof")
        state.value = listing(
            mixedAlbum(),
            missing("Pale Moon", "Fen", ended = FfiLookEnd.NOT_THERE),
            missing("Pale Sun", "Fen", FfiCheckOffer.GONE, notes = listOf(FfiTransferNote.CheckGone)), nightGarden,
            *FfiTransferProblem.entries.map { problem ->
                failed("$problem").copy(title = "Low Tide", notes = listOf(FfiTransferNote.Problem(problem)))
            }.toTypedArray(),
            failed("LATER").copy(
                title = "Low Tide",
                notes = listOf(FfiTransferNote.Problem(FfiTransferProblem.NOT_ADDED), FfiTransferNote.TriesAgain(0)),
            ),
            loading("Amber"),
            step(FfiTransferState.QUEUED, FfiTransferNote.Queued(atSource = true, position = 3u)),
            step(FfiTransferState.WAITING, FfiTransferNote.Waiting(2u)),
            step(FfiTransferState.ORGANIZING, FfiTransferNote.Organizing),
            step(FfiTransferState.ADDING, FfiTransferNote.Adding),
            step(FfiTransferState.IMPORTED, FfiTransferNote.Imported),
            *listOf(
                FfiTransferState.IN_LIBRARY, FfiTransferState.ALREADY_IN_LIBRARY, FfiTransferState.IMPORTED,
                FfiTransferState.CANCELLED,
            ).map(::ended).toTypedArray(),
        )
        openInActivity()
        compose.onNodeWithText("Copper Season").performScrollTo().performClick()
        val broken = listOf(1f, 1.5f, 2f).flatMap { scale ->
            RuntimeEnvironment.setFontScale(scale)
            turnTo("+$language-w320dp-h640dp-port-xhdpi")
            compose.onNodeWithText("Kiln Weather").assertExists()
            compose.brokenWords().map { "$scale $it" }
        }
        assertEquals(emptyList<String>(), broken)
    }

    @Test
    fun englishWordsStayWhole() = assertNoWordIsBroken("en")

    @Test
    fun germanWordsStayWhole() = assertNoWordIsBroken("de")

    @Test
    fun frenchWordsStayWhole() = assertNoWordIsBroken("fr")

    @Test
    fun spanishWordsStayWhole() = assertNoWordIsBroken("es")

    @Test
    fun russianWordsStayWhole() = assertNoWordIsBroken("ru")

    @Test
    fun whatIsOnItsWayIntoTheLibrarySaysWhichStepItIsAt() {
        fun step(title: String, state: FfiTransferState, note: FfiTransferNote) =
            group(title, FfiTransferSection.IN_PROGRESS, item(title, "Senders", state), notes = listOf(note))
        show(
            step("Quiet Antenna", FfiTransferState.WAITING, FfiTransferNote.Waiting(2u)),
            step("Salt Lamp", FfiTransferState.ORGANIZING, FfiTransferNote.Organizing),
            step("Kiln Weather", FfiTransferState.ADDING, FfiTransferNote.Adding),
            step("Tin Roof", FfiTransferState.IMPORTED, FfiTransferNote.Imported),
            byTouch = true,
        )
        compose.saveScreen("library-steps")
        for (words in listOf("Waiting for library (2\u00a0ahead)", "Organizing", "Adding to library", "Imported")) {
            compose.onNodeWithText(words).assertIsDisplayed()
        }
        compose.onNodeWithText("In library").assertDoesNotExist()
    }

    @Test
    fun anAlbumWithAMissedSongCountsTheRestAndNamesEachSong() {
        show(mixedAlbum(), byTouch = true)
        compose.saveScreen("library-album")
        for (part in listOf(
            "1 needs attention\u00a0·", "2 already in your library\u00a0·", "1 still downloading\u00a0·",
            "1 adding\u00a0·", "1 cancelled\u00a0·", "1 failed",
        )) {
            compose.onNodeWithText(part).assertIsDisplayed()
        }
        compose.onNodeWithText("Copper Season").performClick()
        compose.saveScreen("library-album-songs")
        for (words in listOf(
            "Needs attention", "In library", "Already in library", "44%", "Adding to library", "Cancelled", "Failed",
            "The source went offline",
        )) {
            compose.onAllNodesWithText(words).onLast().performScrollTo().assertIsDisplayed()
        }

        holdEnds()
        // Its button is about the missed song, so only the failed one has a menu of its own.
        compose.onNodeWithContentDescription("More options for Brass Orchard").assertDoesNotExist()
        compose.onNodeWithContentDescription("More options for Ash Window").performScrollTo().performClick()
        compose.focusSheet()
        compose.saveScreen("library-song-menu")
        compose.onNodeWithText("Remove from list").performClick()
        compose.runOnIdle { assertEquals(listOf("dismiss [Ash Window.flac]"), asked) }
        compose.onNodeWithContentDescription("More options for Ash Window").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details for Ash Window").assertIsDisplayed()
        compose.onNodeWithText("peer went away").assertIsDisplayed()
    }

    @Test
    fun aMissedSongUnderAnotherQuestionIsLookedForFromItsOwnMenu() {
        val menu = listOf(FfiTransferAction.CHECK_LIBRARY, FfiTransferAction.DETAILS)
        fun album(isChecking: Boolean, ended: FfiLookEnd? = null) = group(
            "Copper Season", FfiTransferSection.NEEDS_MATCH,
            item("Brass Orchard", "Marrow Choir", FfiTransferState.NEEDS_MATCH),
            item("Kiln Weather", "Marrow Choir", FfiTransferState.NEEDS_ATTENTION)
                .copy(menu = menu, details = noTransferDetails, isChecking = isChecking),
            notes = listOf(FfiTransferNote.NeedAttention(1u)),
            check = FfiLibraryCheck(
                missing = 1u, items = listOf("Kiln Weather.flac"),
                offer = if (isChecking) FfiCheckOffer.RUNNING else FfiCheckOffer.READY, ended = ended,
            ),
        )
        show(album(isChecking = false))
        compose.onNodeWithText("Choose match").assertIsDisplayed()
        compose.onNodeWithText("Copper Season").performClick()
        holdEnds()
        compose.onNodeWithContentDescription("More options for Kiln Weather").performScrollTo().performClick()
        compose.focusSheet()
        compose.onNodeWithText("Check library again").performClick()
        compose.runOnIdle {
            assertEquals(listOf("look [Kiln Weather.flac]"), asked)
            state.value = listing(album(isChecking = true))
        }
        compose.onNodeWithText("Checking library…").assertIsDisplayed()
        compose.runOnIdle { state.value = listing(album(isChecking = false, ended = FfiLookEnd.NOT_THERE)) }
        compose.onNodeWithText("Checked again. Not there yet.").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun aFoundSongHandsTheFocusToTheHeadingOfTheNextOneOrOfWhereItWent() {
        val harbor = missing("Harbor Light", "Static Harbor")
        val found = over("Harbor Light", "Static Harbor", FfiTransferState.IN_LIBRARY)
        val pale = missing("Pale Signal", "Senders")
        show(harbor, pale)
        val buttons = compose.onAllNodesWithText("Check library again")
        buttons[0].requestFocus()
        buttons[0].assertIsFocused()
        // It keeps the focus as long as it is there.
        compose.runOnIdle { state.value = listing(missing("Harbor Light", "Static Harbor", FfiCheckOffer.RUNNING), pale) }
        compose.onNodeWithText("Checking library…").assertIsFocused()
        compose.runOnIdle { state.value = listing(pale, found) }
        compose.onNodeWithText("Needs attention").assertIsFocused()

        // It is handed on once.
        compose.onNodeWithText("Check library again").requestFocus()
        compose.onNodeWithText("Check library again").assertIsFocused()
        compose.runOnIdle {
            state.value = listing(found, over("Pale Signal", "Senders", FfiTransferState.ALREADY_IN_LIBRARY))
        }
        compose.onNodeWithText("Completed").assertIsFocused()
    }

    @Test
    fun aSongFoundAfterATapHandsTheFocusToTheHeadingWithoutScrolling() {
        val harbor = missing("Harbor Light", "Static Harbor")
        val loading = (1..12).map { nth ->
            val title = "Quiet Antenna $nth"
            group(title, FfiTransferSection.IN_PROGRESS, item(title, "Senders", FfiTransferState.DOWNLOADING))
        }.toTypedArray()
        val found = over("Harbor Light", "Static Harbor", FfiTransferState.IN_LIBRARY)
        show(harbor, *loading, byTouch = true)
        val button = compose.onNodeWithText("Check library again")
        button.performClick()
        button.assertIsNotFocused()
        compose.runOnIdle {
            assertEquals(listOf("look [Harbor Light.flac]"), asked)
            state.value = listing(*loading, found)
        }
        compose.onNodeWithText("Completed").assertIsFocused().assertIsNotDisplayed()
        compose.onNodeWithText("Quiet Antenna 1").assertIsDisplayed()

        // Whoever went on to something else is left there.
        compose.runOnIdle { state.value = listing(harbor, *loading) }
        holdEnds()
        button.performClick()
        compose.onNodeWithContentDescription("Cancel download: Quiet Antenna 1").performClick()
        compose.runOnIdle { state.value = listing(*loading, found) }
        compose.onNodeWithText("Completed").assert(!isFocused())
    }

    @Test
    fun aSongTakesTheFocusOfItsDotsWhenTheyLeave() {
        fun album(state: FfiTransferState, vararg menu: FfiTransferAction) = group(
            "Copper Season", FfiTransferSection.NEEDS_ATTENTION,
            item("Brass Orchard", "Marrow Choir", FfiTransferState.NEEDS_ATTENTION),
            item("Ash Window", "Marrow Choir", state).copy(menu = menu.toList()),
            check = FfiLibraryCheck(1u, listOf("Brass Orchard.flac"), FfiCheckOffer.READY, ended = null),
        )
        show(album(FfiTransferState.FAILED, FfiTransferAction.TRY_AGAIN))
        compose.onNodeWithText("Copper Season").performClick()
        val dots = compose.onNodeWithContentDescription("More options for Ash Window")
        dots.requestFocus()
        dots.assertIsFocused()
        compose.runOnIdle { state.value = listing(album(FfiTransferState.IN_LIBRARY)) }
        compose.onNodeWithText("Ash Window").assertIsFocused()
    }

    @Test
    fun oneLookForTheSongsOfAnAlbumIsReadOutOnce() {
        val menu = listOf(FfiTransferAction.CHECK_LIBRARY, FfiTransferAction.DETAILS)
        val missed = listOf("Kiln Weather", "Low Furnace")
            .map { item(it, "Marrow Choir", FfiTransferState.NEEDS_ATTENTION).copy(menu = menu) }
        show(
            group(
                "Copper Season", FfiTransferSection.NEEDS_MATCH,
                item("Brass Orchard", "Marrow Choir", FfiTransferState.NEEDS_MATCH),
                *missed.toTypedArray(),
                check = FfiLibraryCheck(
                    missing = 2u, items = missed.map { it.item }, offer = FfiCheckOffer.READY,
                    ended = FfiLookEnd.NOT_THERE,
                ),
            ),
        )
        compose.onNodeWithText("Copper Season").performClick()
        val said = compose.onAllNodesWithText("Checked again. Not there yet.").fetchSemanticsNodes()
        assertEquals(2, said.size)
        assertEquals(1, said.count { SemanticsProperties.LiveRegion in it.config })
    }

    @Test
    fun aDownloadThatComesMovesTheRingsAboveItInAShortList() {
        val (amber, quiet) = loading("Amber") to loading("Quiet Antenna")
        show(amber, quiet, byTouch = true)
        val place = placeOf(ringOf("Amber"))
        assertEquals(listOf("stop [Amber]"), press(place))
        assertHeldAt(place, listing(amber, quiet, loading("Salt Lamp")), "stop [Quiet Antenna]")
    }

    @Test
    fun aListThatFillsTheScreenHoldsOnlyWhatMovedOnIt() {
        val rows = many(::loading)
        show(*rows, byTouch = true)
        val third = placeOf(ringOf("Quiet Antenna 3"))
        compose.runOnIdle { state.value = listing(*rows, loading("Salt Lamp")) }
        assertEquals(listOf("stop [Quiet Antenna 3]"), press(third))
        assertHeldAt(third, listing(loading("Amber"), *rows, loading("Salt Lamp")), "stop [Quiet Antenna 2]")

        // At its end it moves down when it gets shorter.
        toTheEnd()
        val last = placeOf(ringOf("Salt Lamp"))
        assertHeldAt(last, listing(loading("Amber"), *rows), "stop [Quiet Antenna 12]")
    }

    @Test
    fun asManyTapsAsOneLikesOnClearHistoryStopNothing() {
        val done = over("Paper Lanterns", "Static Harbor", FfiTransferState.IN_LIBRARY)
        show(byTouch = true)
        for (running in listOf(arrayOf(loading("Amber"), loading("Salt Lamp")), many(::loading))) {
            compose.runOnIdle { state.value = listing(*running, done) }
            toTheEnd()
            val place = placeOf(compose.onNodeWithText("Clear history"))
            assertEquals(listOf("clear [Paper Lanterns.flac]"), press(place))
            val above = running[running.size - 2].title
            assertHeldAt(place, listing(*running), "stop [$above]")
        }
    }

    @Test
    fun asManyTapsAsOneLikesOnRemoveFromListTakeOneRow() {
        show(byTouch = true)
        for (rows in listOf(arrayOf(failed("Amber"), failed("Salt Lamp")), many(::failed))) {
            compose.runOnIdle { state.value = listing(*rows) }
            toTheEnd()
            val (above, last) = rows.takeLast(2).map { it.title }
            val place = placeOf(compose.onNodeWithContentDescription("Remove from list: $last"))
            assertEquals(listOf("dismiss [$last.flac]"), press(place))
            assertHeldAt(place, listing(*rows.dropLast(1).toTypedArray()), "dismiss [$above.flac]")
        }
    }

    @Test
    fun matchesThatComeLateAreNotChosenByAFingerOnItsWayToAnotherRow() {
        val finding = mapOf("Cold Frame.flac" to MatchPickerUiState(isFinding = true))
        val four = matches(*(1..4).map { edition("r$it", title = "Pressing $it") }.toTypedArray())
        val found = mapOf("Cold Frame.flac" to opened(four) { it.copy(picked = four.candidates[0].key) })
        show(byTouch = true)
        for (rows in listOf(arrayOf(failed("Amber")), many(::failed))) {
            compose.runOnIdle { state.value = listing(nightGarden, *rows).copy(matchPickers = finding) }
            pause()
            // Every place a button had before they came, and where the one that imports is now.
            val places = compose.onAllNodesWithContentDescription("Remove from list: ", substring = true)
                .fetchSemanticsNodes().map { it.boundsInRoot }.filter { it.height > 40f }.map { it.center }
            compose.runOnIdle { state.value = state.value.copy(matchPickers = found) }
            val imports = compose.onAllNodesWithText("Import selected edition").fetchSemanticsNodes().map { it.boundsInRoot }
            assertTrue("$places $imports", places.isNotEmpty() && imports.size == 1)
            for (place in places + imports.filter { it.height > 40f }.map { it.center }) {
                assertEquals("$place", emptyList<String>(), press(place))
            }
        }
    }

    @Test
    fun whatTheListenerScrolledCanBePressedAtOnce() {
        val rows = many(::loading)
        show(*rows, byTouch = true)
        val before = placeOf(ringOf("Quiet Antenna 4"))
        onSheet().performTouchInput { swipe(center, center - Offset(0f, 300f), durationMillis = 400) }
        compose.waitForIdle()
        val place = placeOf(ringOf("Quiet Antenna 4"))
        assertTrue("$before $place", place.y < before.y - 100f)
        assertEquals(listOf("stop [Quiet Antenna 4]"), press(place))
    }

    @Test
    fun aFlickGoesOnWhileRowsMove() {
        val rows = many(::loading)
        show(*rows, byTouch = true)
        fun flick(): Float {
            val before = placeOf(ringOf("Quiet Antenna 5")).y
            onSheet().performTouchInput { swipe(center, center - Offset(0f, 200f), durationMillis = 80) }
            compose.waitForIdle()
            return before - placeOf(ringOf("Quiet Antenna 5")).y
        }
        val free = flick()
        assertTrue("$free", free > 250f)
        ringOf("Quiet Antenna 1").performScrollTo()
        compose.runOnIdle { state.value = listing(loading("Amber"), *rows) }
        assertEquals(free, flick(), 20f)
    }

    @Test
    @OptIn(ExperimentalTestApi::class)
    fun aKeyWorksWhatMoved() {
        val rows = many(::loading)
        show(*rows)
        val ring = ringOf("Quiet Antenna 2")
        ring.requestFocus()
        compose.runOnIdle { state.value = listing(loading("Amber"), *rows) }
        ring.assertIsFocused().performKeyInput { pressKey(Key.Enter) }
        compose.runOnIdle { assertEquals(listOf("stop [Quiet Antenna 2]"), asked) }
    }

    @Test
    fun aTurnedPhoneHoldsNothing() {
        state.value = listing(*many(::loading))
        openInActivity()
        for (side in sides) {
            turnTo(side)
            assertEquals(listOf("stop [Quiet Antenna 2]"), press(placeOf(ringOf("Quiet Antenna 2").performScrollTo())))
        }
    }

    @Test
    fun whatMovedUnderAFingerCannotBePressedForHalfASecond() {
        val stop = "Cancel download: Quiet Antenna"
        val harbor = missing("Harbor Light", "Static Harbor", FfiCheckOffer.RUNNING)
        show(harbor, quietAntenna, nightSwim)
        fun press(title: String) {
            asked.clear()
            compose.onNodeWithContentDescription(title).performClick()
            compose.waitForIdle()
        }
        // Progress moves nothing.
        compose.runOnIdle { state.value = listing(harbor, quietAntenna.copy(percent = 70u), nightSwim) }
        press(stop)
        assertEquals(listOf("stop [Quiet Antenna]"), asked)

        val found = over("Harbor Light", "Static Harbor", FfiTransferState.IN_LIBRARY)
        compose.runOnIdle { state.value = listing(quietAntenna, found, nightSwim) }
        press(stop)
        compose.onNodeWithText("Clear history").performClick()
        compose.waitForIdle()
        assertEquals(emptyList<String>(), asked)
        // TalkBack presses what it reads, not a place.
        compose.onNodeWithContentDescription(stop).performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
        assertEquals(listOf("stop [Quiet Antenna]"), asked)
        holdEnds()
        press(stop)
        assertEquals(listOf("stop [Quiet Antenna]"), asked)
    }

    @Test
    fun aDownloadThatMovesTheImportsHoldsTheirButtonsForHalfASecond() {
        val gone = importSong("Low Water", FfiImportReason.FILES_GONE, main = FfiTransferAction.REMOVE_FROM_LIST)
        val card = importCard(open = openSongs(FfiOpenKind.FAILED, gone, failed = 2))
        val again = importCard(from = "Rips", open = openSongs(FfiOpenKind.FAILED, failedSong("Cold Frame"), failed = 1))
        fun becomes(card: FfiImportCard?, vararg groups: FfiTransferGroup) = compose.runOnIdle {
            asked.clear()
            askedOfImports.clear()
            state.value = listing(*groups).withLibraryImports(libraryImports(*listOfNotNull(card).toTypedArray()), 0)
        }
        fun press(button: SemanticsMatcher): List<String> {
            compose.onNode(button).performClick()
            compose.waitForIdle()
            return (asked + askedOfImports).filterNot { it.startsWith("show ") }
        }
        show(nightSwim)
        for ((shown, button, asks) in listOf(
            Triple(card, hasText("Remove from list"), "remove Low Water"),
            Triple(card, hasContentDescription("Next song"), "next"),
            Triple(card, hasText("Pause"), "PAUSE Incoming"),
            Triple(again, hasText("Try again"), "Cold Frame"),
        )) {
            becomes(shown, nightSwim)
            holdEnds()
            // A new download pushes the cards up.
            becomes(shown, quietAntenna, nightSwim)
            assertEquals("at once: $asks", emptyList<String>(), press(button))
            holdEnds()
            val told = press(button)
            assertTrue("later: $told", told.singleOrNull().orEmpty().contains(asks))
        }

        // The other way round: a card that leaves moves the downloads of a full sheet.
        val many = (1..12).map { loading("Song $it") }.toTypedArray()
        becomes(card, *many)
        holdEnds()
        becomes(null, *many)
        val stop = hasContentDescription("Cancel download: Song 1")
        assertEquals(emptyList<String>(), press(stop))
        holdEnds()
        assertEquals(listOf("stop [Song 1]"), press(stop))
    }

    @Test
    fun aButtonThatDoesSomethingElseCannotBePressedForHalfASecond() {
        val misses = item("Brass Orchard", "Marrow Choir", FfiTransferState.NEEDS_ATTENTION)
        val failed = item("Ash Window", "Marrow Choir", FfiTransferState.FAILED)
        fun album(section: FfiTransferSection, first: FfiTransferItem, check: FfiLibraryCheck?) =
            group("Copper Season", section, first, failed, check = check, removable = listOf("Ash Window.flac"))
        val check = FfiLibraryCheck(
            missing = 1u, items = listOf("Brass Orchard.flac"), offer = FfiCheckOffer.RUNNING, ended = null,
        )
        show(album(FfiTransferSection.NEEDS_ATTENTION, misses, check))
        compose.onNodeWithText("Checking library…").assertIsDisplayed()
        val found = misses.copy(state = FfiTransferState.IN_LIBRARY)
        compose.runOnIdle { state.value = listing(album(FfiTransferSection.FAILED, found, null)) }
        compose.onNodeWithText("Remove from list").performClick()
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
        holdEnds()
        compose.onNodeWithText("Remove from list").performClick()
        compose.runOnIdle { assertEquals(listOf("dismiss [Ash Window.flac]"), asked) }
    }

    @Test
    fun theLineUnderAButtonHoldsWhatItMoves() {
        val pale = missing("Pale Signal", "Senders")
        show(missing("Harbor Light", "Static Harbor", FfiCheckOffer.RUNNING), pale)
        compose.runOnIdle {
            state.value = listing(missing("Harbor Light", "Static Harbor", ended = FfiLookEnd.NOT_THERE), pale)
        }
        // The sheet stands on the lower edge, so the line moves the button above it.
        val buttons = compose.onAllNodesWithText("Check library again")
        buttons[0].performClick()
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
        buttons[1].performClick()
        compose.runOnIdle { assertEquals(listOf("look [Pale Signal.flac]"), asked) }
    }

    @Test
    fun anOpenMenuKeepsItsEntriesInTheirPlaces() {
        val misses = item("Brass Orchard", "Marrow Choir", FfiTransferState.NEEDS_ATTENTION)
        val check = FfiLibraryCheck(
            missing = 1u, items = listOf("Brass Orchard.flac"), offer = FfiCheckOffer.READY, ended = null,
        )
        fun album(second: FfiTransferState, vararg menu: FfiTransferAction) = group(
            "Copper Season", FfiTransferSection.NEEDS_ATTENTION, misses, item("Salt Lamp", "Marrow Choir", second),
            check = check,
        ).copy(menu = menu.toList())
        show(album(FfiTransferState.DOWNLOADING, FfiTransferAction.STOP_DOWNLOADS, FfiTransferAction.DETAILS))
        val dots = compose.onNodeWithContentDescription("More options for Copper Season")
        dots.performClick()
        compose.focusSheet()
        fun top(word: String) = compose.onNodeWithText(word).getUnclippedBoundsInRoot().top
        val before = top("Details")
        compose.runOnIdle {
            val failed = album(FfiTransferState.FAILED, FfiTransferAction.DETAILS, FfiTransferAction.REMOVE_FROM_LIST)
            state.value = listing(failed)
        }
        compose.onNodeWithText("Remove from list").assertDoesNotExist()
        assertEquals(before, top("Details"))
        compose.onNodeWithText("Cancel album downloads").assertIsNotEnabled().performClick()
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
        holdEnds()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details for Copper Season").assertIsDisplayed()
    }

    private fun setClock(hours: Int) = Settings.System.putString(
        RuntimeEnvironment.getApplication().contentResolver, Settings.System.TIME_12_24, "$hours",
    )

    @Test
    fun anImportThatRunsAgainByItselfSaysWhen() {
        setClock(24)
        val at = Instant.now()
        val time = DateTimeFormatter.ofPattern("HH:mm").withZone(ZoneId.systemDefault()).format(at)
        val kept = item("Low Tide", "Mira Vale", FfiTransferState.FAILED)
        val waits = group(
            "Low Tide", FfiTransferSection.FAILED, kept, kept = kept,
            notes = listOf(
                FfiTransferNote.Problem(FfiTransferProblem.NOT_ADDED), FfiTransferNote.TriesAgain(at.epochSecond),
            ),
            details = noTransferDetails.copy(triesAgainAt = at.epochSecond),
        )
        show(waits)
        compose.onNodeWithText("Tries again by itself at $time", substring = true).assertIsDisplayed()
        compose.onNodeWithText("Try again").assertIsDisplayed()
        compose.saveScreen("transfers-tries-again")
        compose.onNodeWithContentDescription("More options for Low Tide").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Next try").assertIsDisplayed()
        compose.onNodeWithText("Today, $time").assertIsDisplayed()
    }

    @Test
    fun theDetailsSayWhenTheLibraryWasLastLookedThrough() {
        setClock(24)
        val now = Instant.now()
        fun details(at: Instant) = noTransferDetails.copy(
            results = listOf(FfiTransferResult(FfiSongResult.NotListed(FfiNotListed.NOT_THERE), listOf("Harbor Light"))),
            lastCheck = at.epochSecond,
        )
        show(missing("Harbor Light", "Static Harbor").copy(menu = listOf(FfiTransferAction.DETAILS), details = details(now)))
        compose.onNodeWithContentDescription("More options for Harbor Light").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        compose.saveScreen("library-details")
        compose.onNodeWithText("Last check").assertIsDisplayed()
        val clock = DateTimeFormatter.ofPattern("HH:mm").withZone(ZoneId.systemDefault())
        compose.onNodeWithText("Today, ${clock.format(now)}").assertIsDisplayed()

        val earlier = Instant.parse("2025-03-05T12:32:00Z")
        compose.runOnIdle {
            state.value = listing(missing("Harbor Light", "Static Harbor").copy(details = details(earlier)))
        }
        compose.onNodeWithText("Mar 5, 2025, ${clock.format(earlier)}").assertIsDisplayed()

        setClock(12)
        val later = Instant.parse("2025-03-05T18:32:00Z")
        compose.runOnIdle {
            state.value = listing(missing("Harbor Light", "Static Harbor").copy(details = details(later)))
        }
        val twelve = DateTimeFormatter.ofPattern("h:mm a", Locale.US).withZone(ZoneId.systemDefault())
        val said = compose.onNodeWithText("Mar 5, 2025, ", substring = true).fetchSemanticsNode()
            .config[SemanticsProperties.Text].single().text
        // The space before the half of the day is one of several, by the version of Android.
        assertEquals("Mar 5, 2025, ${twelve.format(later)}", said.replace('\u202f', ' '))
    }

    @Test
    fun theDetailsSayInTheirOwnWordsWhyTheLibraryCouldNotBeLookedThrough() {
        val reasons = mapOf(
            FfiNotListed.UNREACHABLE to "Could not reach Navidrome.",
            FfiNotListed.PAUSED to "Navidrome is temporarily paused after repeated connection failures.",
            FfiNotListed.SIGN_IN to "Navidrome rejected the saved credentials.",
            FfiNotListed.NOT_LINKED to "Connect your Navidrome account first.",
            FfiNotListed.REFUSED to "Navidrome refused the request.",
            FfiNotListed.SCAN_FAILED to "Navidrome library scan failed.",
        )
        fun because(why: FfiNotListed) = missing("Harbor Light", "Static Harbor").copy(
            menu = listOf(FfiTransferAction.DETAILS),
            details = noTransferDetails.copy(
                results = listOf(FfiTransferResult(FfiSongResult.NotListed(why), listOf("Harbor Light"))),
            ),
        )
        show(because(FfiNotListed.UNREACHABLE))
        compose.onNodeWithContentDescription("More options for Harbor Light").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        for ((why, words) in reasons) {
            compose.runOnIdle { state.value = listing(because(why)) }
            compose.onNodeWithText(words).assertIsDisplayed()
        }
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun aNarrowGermanPhoneKeepsTitleAndButtonWhole() {
        show(
            missing("Harbor Light", "Static Harbor", ended = FfiLookEnd.NOT_THERE),
            over("Hollow Coast", "Mira Vale", FfiTransferState.ALREADY_IN_LIBRARY),
            over("Tin Roof", "Fen", FfiTransferState.IMPORTED),
            byTouch = true,
        )
        compose.saveScreen("library-de-320")
        compose.onNodeWithText("Mediathek erneut prüfen").assertHeightIsEqualTo(48.dp)
        fun boundsOf(text: String) =
            compose.onNodeWithText(text, useUnmergedTree = true).performScrollTo().getUnclippedBoundsInRoot()
        assertEquals(320f - 20f - 14f, boundsOf("Importiert").right.value, 0.5f)
        // These words are on the line under the artist.
        val (artist, words) = boundsOf("Mira Vale") to boundsOf("Bereits in Mediathek")
        assertEquals(artist.left.value, words.left.value, 0.5f)
        assertEquals(19.5f, (words.top - artist.top).value, 0.5f)
        compose.runOnIdle { state.value = listing(mixedAlbum()) }
        holdEnds()
        compose.onNodeWithText("Copper Season").performScrollTo().performClick()
        compose.saveScreen("library-album-de-320")
    }

    @Test
    fun theRingOfAnAlbumStopsAllThatStillLoadsAndThatOfASongOnlyTheSong() {
        show(copperSeason)
        compose.onNodeWithContentDescription("Cancel album downloads: Copper Season")
            .assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("Copper Season").performClick()
        holdEnds()
        compose.saveScreen("transfers-loading")
        compose.onNodeWithText("44%").assertIsDisplayed()
        compose.onNodeWithContentDescription("Cancel download: Low Furnace").performClick()
        compose.onNodeWithContentDescription("Cancel download: Brass Orchard").assertDoesNotExist()
        compose.runOnIdle {
            assertEquals(listOf("stop [Kiln Weather, Low Furnace]", "stop [Low Furnace]"), asked)
        }
    }

    @Test
    fun anOpenAlbumStaysOpenWhenTheDownloadAboveItLeaves() {
        val amber = group(
            "Amber", FfiTransferSection.IN_PROGRESS,
            item("Amber", "Senders", FfiTransferState.DOWNLOADING), notes = listOf(FfiTransferNote.Downloading(90u)),
        )
        show(amber, copperSeason)
        compose.onNodeWithText("Copper Season").performClick()
        compose.onNodeWithText("Kiln Weather").assertIsDisplayed()
        compose.runOnIdle { state.value = listing(copperSeason) }
        compose.onNodeWithText("Amber").assertDoesNotExist()
        compose.onNodeWithText("Kiln Weather").assertIsDisplayed()

        // Nor does it close when one of its songs moves it to another section.
        val failed = copperSeason.copy(
            section = FfiTransferSection.FAILED,
            notes = listOf(FfiTransferNote.Problem(FfiTransferProblem.SOURCE_OFFLINE)),
        )
        compose.runOnIdle { state.value = listing(failed) }
        compose.onNodeWithText("Kiln Weather").assertIsDisplayed()
    }

    @Test
    fun anAlbumWithAFailedSongSaysWhatStillLoadsAndCanBeStopped() {
        val album = group(
            "Copper Season", FfiTransferSection.FAILED,
            item("Brass Orchard", "Marrow Choir", FfiTransferState.FAILED, "Copper Season"),
            item("Kiln Weather", "Marrow Choir", FfiTransferState.DOWNLOADING, "Copper Season", progress = 44.0),
            item("Low Furnace", "Marrow Choir", FfiTransferState.QUEUED, "Copper Season", progress = 0.0),
            item("Salt Lamp", "Marrow Choir", FfiTransferState.DOWNLOADING, "Copper Season", progress = 71.0),
            notes = listOf(
                FfiTransferNote.Problem(FfiTransferProblem.SOURCE_OFFLINE), FfiTransferNote.StillDownloading(3u),
            ),
            removable = listOf("Brass Orchard.flac"),
        )
        show(album, paperLanterns)
        compose.saveScreen("transfers-failed-loading")
        compose.onNodeWithText("The source went offline\u00a0·").assertIsDisplayed()
        compose.onNodeWithText("3 still downloading").assertIsDisplayed()
        compose.onNodeWithContentDescription("More options for Copper Season").performClick()
        compose.focusSheet()
        compose.saveScreen("menu-failed-loading")
        compose.onNodeWithText("Discard downloaded files…").assertDoesNotExist()
        compose.onNodeWithText("Cancel album downloads").performClick()
        compose.runOnIdle { assertEquals(listOf("stop [Kiln Weather, Low Furnace, Salt Lamp]"), asked) }
    }

    @Test
    fun whatARowShowsStartsAndEndsOnTheSameLines() {
        assertOneMarginOnEveryCard("Choose match", "Remove from list")
        for ((group, heading) in listOf(nightGarden to "Needs a match", glasshouse to "Failed")) {
            compose.runOnIdle { state.value = listing(group) }
            val line = compose.onNodeWithText(heading).performScrollTo().getUnclippedBoundsInRoot()
            val sheet = compose.drawScreen()
            val rows = (2 * line.top.value).toInt() until (2 * line.bottom.value).toInt()
            val icon = (1 until sheet.width).first { x -> rows.any { sheet.getPixel(x, it) != sheet.getPixel(0, it) } }
            assertEquals("icon of $heading", 20f, icon / 2f, 0.5f)
        }

        val album = group(
            "Night Garden", FfiTransferSection.NEEDS_MATCH,
            item(names[0], "Hollow Pines", FfiTransferState.NEEDS_MATCH, "Night Garden"),
            item(names[1], "Hollow Pines", FfiTransferState.IN_LIBRARY, "Night Garden"),
            notes = listOf(FfiTransferNote.AlreadyIn(1u)),
        )
        compose.runOnIdle { state.value = listing(album) }
        holdEnds()
        compose.onNodeWithText("Night Garden").performClick()
        val button = compose.onNodeWithText("Choose match").getUnclippedBoundsInRoot()
        val song = compose.onNodeWithText(names[1]).getUnclippedBoundsInRoot()
        val inLibrary = compose.onNodeWithText("In library").getUnclippedBoundsInRoot()
        assertEquals(button.left.value, song.left.value, 0.5f)
        assertEquals(button.right.value, inLibrary.right.value, 0.5f)
        // The dots, not their button, which ends with the card.
        val dots = compose.onNodeWithContentDescription("More options for Night Garden").getUnclippedBoundsInRoot()
        val sheet = compose.drawScreen()
        val middle = (dots.top + dots.bottom).value.toInt()
        val across = edges(sheet.width) { sheet.getPixel(it, middle) }.filter { it > dots.left.value }
        assertEquals("end of the dots", button.right.value, across.last { it < dots.right.value - 2f }, 1f)
        assertEquals("end of their button", button.right.value + 14f, dots.right.value, 0.5f)
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aNarrowPhoneKeepsTheSameMargin() = assertOneMarginOnEveryCard("Choose match", "Remove from list")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun aNarrowGermanPhoneKeepsTheSameMargin() = assertOneMarginOnEveryCard("Treffer wählen", "Aus der Liste entfernen")

    @Test
    fun whatIsTouchedReachesOverTheRowAndStaysLarge() {
        show(nightGarden, quietAntenna)
        for ((button, answer) in listOf(
            "Cancel download: Quiet Antenna" to "stop [Quiet Antenna]",
            "More options for Night Garden" to "",
        )) {
            compose.onNodeWithContentDescription(button).performScrollTo()
                .assertWidthIsAtLeast(48.dp).assertHeightIsAtLeast(48.dp)
                .performTouchInput { click(Offset(centerX, 1f)) }
            compose.runOnIdle { assertEquals(answer, asked.lastOrNull().orEmpty()) }
            asked.clear()
        }
        compose.focusSheet()
        compose.onNodeWithText("Discard downloaded files…").assertIsDisplayed()
    }

    @Test
    fun whyNothingIsKeptAnyMoreIsReadInTheSheet() {
        val kept = group(
            "Low Water", FfiTransferSection.NEEDS_MATCH, item("Low Water", "Tidal Glass", FfiTransferState.NEEDS_MATCH),
        )
        val lost = lowWater.copy(
            keptItem = null, removable = listOf("Low Water.flac"),
            main = FfiTransferAction.REMOVE_FROM_LIST, menu = listOf(FfiTransferAction.DETAILS),
        )
        var answer = CompletableDeferred<Nothing>()
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
            override suspend fun fetchImportChoices(item: String): FfiMatchChoices = answer.await()
            override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice, job: String?) = answer.await()
        }
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        imports = TransferImportController(
            scope = CoroutineScope(Dispatchers.Unconfined),
            readState = { state.value },
            updateState = { transform -> state.value = transform(state.value) },
            coreProvider = { core },
            session = { 0L },
            text = context::getString,
            onRefused = { state.value = state.value.copy(notice = UiNotice(it, isError = true)) },
            ioDispatcher = Dispatchers.Unconfined,
        )
        show(kept)
        val unread = mutableListOf<String>()
        for (asks in listOf("a match", "an import")) {
            // The list and the refusal come on two ways, so either can be the first.
            for (listFirst in listOf(true, false)) {
                compose.runOnIdle {
                    answer = CompletableDeferred()
                    state.value = listing(kept)
                }
                pause()
                if (asks == "a match") {
                    compose.onNodeWithText("Choose match").performClick()
                } else {
                    compose.onNodeWithContentDescription("More options for Low Water").performClick()
                    compose.focusSheet()
                    compose.onNodeWithText("Import with current tags").performClick()
                }
                val lose = { state.value = state.value.copy(transferSnapshot = listing(lost).transferSnapshot) }
                compose.runOnIdle {
                    if (listFirst) lose()
                    answer.completeExceptionally(
                        FfiException.TransferRefused(FfiTransferRefusal.FILES_GONE, gone = true),
                    )
                    if (!listFirst) lose()
                }
                compose.focusSheet()
                compose.saveScreen("transfers-files-gone")
                compose.onNodeWithText("Could not be added to your library").assertIsDisplayed()
                val reason = compose.onAllNodesWithText(
                    "The downloaded files are gone or have changed. Download the music again.",
                )
                if (reason.fetchSemanticsNodes().isEmpty()) unread += "$asks, list first: $listFirst"
                else reason[0].assertIsDisplayed()
                compose.runOnIdle { assertEquals(emptyMap<String, MatchPickerUiState>(), state.value.matchPickers) }
            }
        }
        assertEquals(emptyList<String>(), unread)
    }

    @Test
    fun theMenuSetsTheDeletionApartAndOnlyOpensItsReview() {
        show(nightGarden, paperLanterns)
        val menus = compose.onAllNodesWithContentDescription("More options for", substring = true)
        assertEquals(1, menus.fetchSemanticsNodes().size)
        compose.onNodeWithContentDescription("More options for Night Garden").performScrollTo().performClick()
        compose.focusSheet()
        compose.saveScreen("menu")
        compose.onNodeWithText("Nothing is deleted until you confirm.").assertIsDisplayed()
        compose.onNodeWithText("Discard downloaded files…").performClick()
        compose.runOnIdle { assertEquals(listOf("review Cold Frame.flac Night Garden"), asked) }

        for ((label, choice) in listOf(
            "Import with current tags" to FfiImportChoice.AsIs,
            "Try matching again" to FfiImportChoice.Auto,
        )) {
            compose.onNodeWithContentDescription("More options for Night Garden").performClick()
            compose.focusSheet()
            compose.onNodeWithText(label).performClick()
            compose.runOnIdle { assertEquals("import Cold Frame.flac $choice", asked.last()) }
        }
    }

    private fun assertMenuEndsWithTheCard(title: String, button: String) {
        val content = compose.onNodeWithText(button).performScrollTo().getUnclippedBoundsInRoot()
        val dots = compose.onNodeWithContentDescription(title).getUnclippedBoundsInRoot()
        compose.onNodeWithContentDescription(title).performClick()
        compose.focusSheet()
        val menu = compose.runOnIdle {
            val view = WindowInspector.getGlobalWindowViews().last()
            val at = view.layoutParams as WindowManager.LayoutParams
            listOf(at.x, at.y, at.x + view.width, at.y + view.height).map { it / 2f }
        }
        val (left, top, right, bottom) = menu
        assertEquals("width of the menu", 280f, right - left, 0f)
        // On the narrowest phone the margin of the page moves it past the end of the card's content.
        assertEquals("right edge of the menu", maxOf(content.right.value, 16f + 280f), right, 0f)
        if (top > dots.top.value) {
            assertEquals("under the dots", 4f, top - dots.bottom.value, 0f)
        } else {
            assertEquals("over the dots", 4f, dots.top.value - bottom, 0f)
        }
    }

    @Test
    fun theMenuEndsOnTheMarginOfItsCardRightAtTheDots() {
        show(nightGarden, lowWater, quietAntenna, copperSeason, paperLanterns, nightSwim)
        assertMenuEndsWithTheCard("More options for Night Garden", "Choose match")
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theMenuOfALowCardOpensAboveItsDots() {
        show(lowWater)
        assertMenuEndsWithTheCard("More options for Low Water", "Try again")
    }

    @Test
    @Config(qualifiers = "en-w1280dp-h800dp-xhdpi")
    fun theMenuStaysInsideTheSheetOnAWideScreen() {
        show(nightGarden, quietAntenna, copperSeason, paperLanterns, nightSwim)
        val dots = compose.onNodeWithContentDescription("More options for Night Garden").getUnclippedBoundsInRoot()
        compose.onNodeWithContentDescription("More options for Night Garden").performClick()
        compose.focusSheet()
        val right = compose.runOnIdle {
            val view = WindowInspector.getGlobalWindowViews().last()
            (view.layoutParams as WindowManager.LayoutParams).x + view.width
        }
        assertTrue("$right $dots", right / 2f < dots.right.value)
    }

    @Test
    fun aFailedImportIsTriedAgainFirstAndCanStillBeMatched() {
        show(lowWater)
        compose.onNodeWithText("Try again").assertHeightIsAtLeast(48.dp).performClick()
        compose.runOnIdle { assertEquals(listOf("import Low Water.flac ${FfiImportChoice.Auto}"), asked) }
        compose.onNodeWithContentDescription("More options for Low Water").performClick()
        compose.focusSheet()
        compose.saveScreen("menu-failed")
        val order = tops("Choose match", "Import with current tags", "Details", "Discard downloaded files…")
        assertEquals(order.sorted(), order)
        compose.onNodeWithText("Choose match").performClick()
        picker(MatchPickerUiState(isFinding = true), "Low Water.flac")
        compose.onNodeWithText("Finding matches…").assertIsDisplayed()
        compose.runOnIdle { assertEquals("match Low Water.flac", asked.last()) }
    }

    @Test
    fun theDetailsSayWhatTheListLeavesOutUntilTheyAreClosed() {
        val said = "beets: skipped, 2 candidates below the threshold"
        val failed = group(
            "Night Garden", FfiTransferSection.FAILED,
            item(names[0], "Hollow Pines", FfiTransferState.FAILED, "Night Garden"),
            item(names[1], "Hollow Pines", FfiTransferState.IN_LIBRARY, "Night Garden"),
            notes = listOf(FfiTransferNote.Problem(FfiTransferProblem.NOT_ADDED)), kept = item(names[0], "", FfiTransferState.FAILED),
            details = FfiTransferDetails(
                results = listOf(
                    FfiTransferResult(FfiSongResult.Problem(FfiTransferProblem.NOT_ADDED, said), listOf(names[0])),
                    FfiTransferResult(FfiSongResult.InLibrary, listOf(names[1])),
                ),
                service = "Soulseek", sources = listOf("vinyl_attic"), sizeBytes = 64_000_000uL, speedBps = 0.0,
                file = null, keptIn = "/downloads/Night Garden", output = "Skipping.", lastCheck = null, jobId = null,
            ),
        )
        show(failed)
        compose.onNodeWithText(said).assertDoesNotExist()
        compose.onNodeWithContentDescription("More options for Night Garden").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        // It is about the download, not about the place it has on the list.
        compose.runOnIdle { state.value = listing(paperLanterns) }
        compose.focusSheet()
        compose.saveScreen("details")
        for (text in listOf(
            "Details for Night Garden", "Cold Frame: Could not be added to your library", said,
            "Greenhouse Radio: In library", "Soulseek", "vinyl_attic", "61 MB", "/downloads/Night Garden", "Skipping.",
        )) {
            compose.onNodeWithText(text).assertExists()
        }
        // What is not known is left out.
        compose.onNodeWithText("Speed").assertDoesNotExist()
        compose.onNodeWithText("File").assertDoesNotExist()
        compose.onNodeWithText("Close").assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("Details for Night Garden").assertDoesNotExist()
    }

    private val unmatched = "No file is close enough"
    private val hollowLake = group(
        "Hollow Lake", FfiTransferSection.FAILED, item("Hollow Lake", "Tidal Glass", FfiTransferState.FAILED),
        notes = listOf(FfiTransferNote.Problem(FfiTransferProblem.NOT_FOUND)), lossyService = "YouTube Music",
        details = noTransferDetails.copy(
            results = listOf(
                FfiTransferResult(FfiSongResult.Problem(FfiTransferProblem.NOT_FOUND, unmatched), listOf("Hollow Lake")),
            ),
            service = "YouTube Music", jobId = "j1",
        ),
    )

    private fun showDetails(of: FfiTransferGroup) {
        show(of)
        compose.onNodeWithContentDescription("More options for ${of.title}").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
    }

    @Test
    fun theDetailsSayWhatTheServerRecordedAboutASearch() {
        val searched = FfiDiagnosis(
            failure = FfiDiagnosisFailure(
                stage = FfiDiagnosisStage.SOURCE_SEARCH, code = "search_all_filtered", said = unmatched,
                advice = FfiRetryAdvice.OTHER_QUERY, action = "Allow lossy files", actionPlace = "Settings",
            ),
            attempts = listOf(
                FfiDiagnosisAttempt(
                    attempt = 1u, source = "vinyl_attic", service = "Soulseek", seconds = 125u,
                    outcome = "failed", said = "Remote file error",
                ),
            ),
            search = FfiDiagnosisSearch(
                query = "tidal glass hollow lake", responses = 1u, files = 9u, locked = 2u, belowFloor = 0u,
                notAudio = 3u, rejected = listOf(FfiRejectedFor("version_veto", 4u)),
                closest = listOf(FfiRejectedFile("Hollow Lake (live).mp3", "tapehead", "duration_delta")),
            ),
            timeline = listOf(
                FfiDiagnosisEvent(
                    FfiDiagnosisStage.SOURCE_SEARCH, "search_diagnostics", told = listOf("slskd"),
                    responses = 1uL, files = 9uL,
                ),
                // A step of a later server.
                FfiDiagnosisEvent(null, "shelved", told = listOf("The shelf is full"), responses = null, files = null),
            ),
        )
        showDetails(hollowLake)
        // On the row, and beside the service.
        compose.onAllNodesWithText("LOSSY · YOUTUBE MUSIC").assertCountEquals(2)
        compose.onNodeWithText("Loading diagnostics...").assertExists()
        compose.runOnIdle { assertEquals(listOf("diagnose j1"), asked) }
        diagnosis.complete(Result.success(searched))
        compose.focusSheet()
        compose.saveScreen("transfers-details-search")
        for (text in listOf(
            "Source search · Try another search query", "search_all_filtered", "Action: Allow lossy files (Settings)",
            "Tried sources (1)", "#1 vinyl_attic · Soulseek", "Failed · 2m 05s", "Remote file error",
            "Search diagnostics", "1 response, 9 files · 2 locked · 3 non-audio", "Query: tidal glass hollow lake",
            "Different version (live/remix): 4", "Closest skipped results", "Hollow Lake (live).mp3",
            "Duration mismatch · tapehead",
        )) {
            compose.onNodeWithText(text).assertExists()
        }
        // The result above it says that already.
        compose.onAllNodesWithText(unmatched).assertCountEquals(1)
        val steps = "Source search · search_diagnostics · slskd · 1 response, 9 files"
        compose.onNodeWithText(steps).assertDoesNotExist()
        compose.onNodeWithText("Stage timeline (2)").performScrollTo().performClick()
        compose.onNodeWithText(steps).assertExists()
        compose.onNodeWithText("shelved · The shelf is full").assertExists()
    }

    @Test
    fun theDetailsSayWhenTheServerDoesNotAnswer() {
        diagnosis.complete(Result.failure(FfiException.Http("no route to music.example")))
        showDetails(hollowLake)
        compose.onNodeWithText("Could not reach the server", substring = true).assertExists()
        compose.onNodeWithText("music.example", substring = true).assertDoesNotExist()
        compose.onNodeWithText(unmatched).assertExists()
    }

    @Test
    fun theDetailsSayWhenTheServerRecordedNothing() {
        diagnosis.complete(Result.success(FfiDiagnosis(null, emptyList(), null, emptyList())))
        showDetails(hollowLake)
        compose.onNodeWithText("No additional diagnostics recorded for this job.").assertExists()
    }

    @Test
    fun aSongThatLoadsOpensItsDetails() {
        show(quietAntenna, nightGarden)
        compose.onNodeWithText("Quiet Antenna").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details for Quiet Antenna").assertIsDisplayed()
    }

    @Test
    fun theButtonSaysWhatItDoesUntilTheMatchesAreOpen() {
        show(nightGarden)
        compose.onNodeWithText("Choose match").assertHeightIsAtLeast(48.dp).performClick()
        picker(MatchPickerUiState(isFinding = true))
        compose.onNodeWithText("Finding matches…").performClick()
        compose.runOnIdle { assertEquals(listOf("match Cold Frame.flac"), asked) }

        val refusal = TransferRefusal(TransferRequest.FIND_MATCHES, "Could not reach the server.")
        compose.runOnIdle {
            state.value = state.value.copy(
                matchPickers = emptyMap(), transferRefusals = mapOf("Cold Frame.flac" to refusal),
            )
        }
        compose.saveScreen("transfers-refused")
        compose.onNodeWithText("Could not reach the server.").assertIsDisplayed()
        compose.onNodeWithText("Choose match").assertIsDisplayed()

        picker(opened(editions))
        pause()
        compose.onNodeWithText("Hide matches").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(listOf("match Cold Frame.flac", "hide Cold Frame.flac"), asked) }
    }

    @Test
    fun aSecondPressNeverMeansWhatTheFirstOnePutThere() {
        show(lowWater)
        picker(opened(editions), "Low Water.flac")
        // Not read yet either.
        compose.onNodeWithText("Hide matches").performClick()
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
        pause()
        val hide = compose.onNodeWithText("Hide matches").getUnclippedBoundsInRoot()
        compose.onNodeWithText("Hide matches").performClick()
        compose.runOnIdle {
            assertEquals(listOf("hide Low Water.flac"), asked)
            state.value = state.value.copy(matchPickers = emptyMap())
        }
        // Under a failed import the button tries again by itself.
        assertEquals(hide.height, compose.onNodeWithText("Try again").getUnclippedBoundsInRoot().height)
        compose.onNodeWithText("Try again").performClick()
        compose.runOnIdle { assertEquals(listOf("hide Low Water.flac"), asked) }
        pause()
        compose.onNodeWithText("Try again").performClick()
        val sent = listOf("hide Low Water.flac", "import Low Water.flac ${FfiImportChoice.Auto}")
        compose.runOnIdle { assertEquals(sent, asked) }
    }

    @Test
    fun aSecondPressOnShowAllLeavesTheChoiceMadeBefore() {
        show(nightGarden)
        val many = matches(*(1..8).map { edition("r$it", title = "Edition $it") }.toTypedArray())
        picker(opened(many) { it.copy(picked = many.candidates[0].key) })
        val line = compose.onNodeWithText("Show all 8 matches")
        val before = line.performScrollTo().getUnclippedBoundsInRoot()
        line.performClick()
        // The place of the line is one of the sixth match now.
        val sixth = compose.onNodeWithText("Edition 6").performScrollTo().getUnclippedBoundsInRoot()
        assertTrue("$before $sixth", sixth.height > before.height)
        compose.onNodeWithText("Edition 6").performClick()
        compose.onNodeWithText("Edition 1").performScrollTo().assertIsSelected()
        pause()
        compose.onNodeWithText("Edition 6").performScrollTo().performClick().assertIsSelected()
        compose.onNodeWithText("Edition 7").performScrollTo().performClick().assertIsSelected()
    }

    /** What the sheet has read out besides the reasons on its cards and the connection. Without words it is no stop. */
    private fun readOut(): List<String> {
        val isQuiet = SemanticsMatcher("is a live region that shows nothing") {
            SemanticsProperties.LiveRegion in it.config && SemanticsProperties.Text !in it.config
        }
        // One of them tells about the connection, the other about the cards.
        val said = compose.onAllNodes(isQuiet).assertCountEquals(2)
        return (0..1).flatMap { nth ->
            said[nth].assertIsDisplayed().fetchSemanticsNode().config
                .getOrElse(SemanticsProperties.ContentDescription) { emptyList() }
        }.onEach { assertTrue("a stop without words", it.isNotEmpty()) }
    }

    @Test
    fun whatTheCardBeginsToDoAndFindsIsReadOutOnce() {
        show(nightGarden)
        assertEquals(emptyList<String>(), readOut())
        val title = compose.onNodeWithText("Night Garden").getUnclippedBoundsInRoot()
        picker(MatchPickerUiState(isFinding = true))
        assertEquals(listOf("Finding matches…"), readOut())
        picker(opened(editions))
        assertEquals(listOf("2 matches found"), readOut())
        picker(MatchPickerUiState(isFinding = true))
        picker(opened(matches()))
        assertEquals(listOf("No automatic matches found."), readOut())
        // Matches that did not load again say why instead.
        picker(MatchPickerUiState(isFinding = true))
        compose.waitForIdle()
        picker(opened(editions).copy(reloadRefusal = "Could not reach the server."))
        assertEquals(emptyList<String>(), readOut())

        val importing = nightGarden.copy(importSent = true)
        compose.runOnIdle { state.value = state.value.copy(transferSnapshot = listing(importing).transferSnapshot) }
        assertEquals(listOf("Importing…"), readOut())
        // Refused, the reason alone is read.
        compose.runOnIdle { state.value = state.value.copy(transferSnapshot = listing(nightGarden).transferSnapshot) }
        assertEquals(emptyList<String>(), readOut())

        // On another card, as in another section, it was said before.
        compose.runOnIdle { state.value = listing() }
        compose.waitForIdle()
        compose.runOnIdle { state.value = listing(importing) }
        compose.onNodeWithText("Importing…").assertIsDisplayed()
        assertEquals(emptyList<String>(), readOut())
        assertEquals("takes no room", title.height, compose.onNodeWithText("Night Garden").getUnclippedBoundsInRoot().height)
    }

    private val songs = matches(
        recording("s1", "Night Garden", 2021, "US"), recording("s2", "Tour CD", 2022, "DE"), kind = FfiMatchKind.TRACK,
    )

    @Test
    @Config(qualifiers = "en-w390dp-h560dp-xhdpi")
    fun whatACardBeginsToDoIsReadOutWhileItsHeadIsScrolledAway() {
        show(nightGarden, lowWater)
        val draft = opened(editions) { it.copy(waysOpen = true, openWay = ImportWay.TAGS, asked = ImportWay.TAGS) }
        picker(draft)
        compose.onNodeWithText("Import with these tags").performScrollTo().press()
        compose.onNodeWithText("Hide matches").assertIsNotDisplayed()
        compose.runOnIdle { assertEquals(1, asked.size) }
        val importing = nightGarden.copy(importSent = true)
        compose.runOnIdle { state.value = state.value.copy(transferSnapshot = listing(importing, lowWater).transferSnapshot) }
        assertEquals(listOf("Importing…"), readOut())
        compose.onAllNodesWithContentDescription("Importing…").assertCountEquals(1)

        // With two at work, each is named.
        compose.runOnIdle {
            val finding = "Low Water.flac" to MatchPickerUiState(isFinding = true)
            state.value = state.value.copy(matchPickers = state.value.matchPickers + finding)
        }
        assertEquals(listOf("Low Water, Finding matches…"), readOut())
        compose.runOnIdle {
            val found = "Low Water.flac" to opened(songs)
            state.value = state.value.copy(matchPickers = state.value.matchPickers + found)
        }
        assertEquals(listOf("Low Water, 2 matches found"), readOut())
        // Nobody needs the number once they are hidden.
        compose.runOnIdle { state.value = state.value.copy(matchPickers = emptyMap()) }
        assertEquals(emptyList<String>(), readOut())
    }

    /** Taps where something was, whatever is there now. */
    private fun tapAt(place: Offset) {
        val close = compose.onNodeWithContentDescription("Close")
        val from = close.fetchSemanticsNode().positionInRoot
        close.performTouchInput { click(place - from) }
    }

    private fun boundsOf(text: String) = compose.onNodeWithText(text).fetchSemanticsNode().boundsInRoot

    @Test
    fun aSecondTapWhereChooseMatchWasImportsNothing() {
        show(nightGarden)
        val place = boundsOf("Choose match").center
        compose.onNodeWithText("Choose match").performClick()
        // Opened before, it still shows the ways that were unfolded then.
        picker(opened(editions) { it.copy(picked = editions.candidates[0].key, waysOpen = true) }, isHeld = true)
        assertTrue("$place", boundsOf("Import tracks separately").contains(place))
        tapAt(place)
        compose.runOnIdle { assertEquals(listOf("match Cold Frame.flac"), asked) }
        pause()
        tapAt(place)
        val import = "import Cold Frame.flac ${FfiImportChoice.AsSingletons}"
        compose.runOnIdle { assertEquals(listOf("match Cold Frame.flac", import), asked) }
    }

    @Test
    fun nothingImportsRightAfterTheMatchesOpenedOrMovedIt() {
        fun ways(open: ImportWay?) = opened(editions) {
            it.copy(picked = editions.candidates[0].key, waysOpen = true, openWay = open, link = "https://musicbrainz.org/release/5f8c")
        }
        show(nightGarden, lowWater)
        val lost = mutableListOf<String>()
        val early = mutableListOf<String>()
        fun check(button: String) {
            val node = compose.onNodeWithText(button).performScrollTo()
            node.performClick()
            compose.runOnIdle {
                if (asked.isNotEmpty()) early += button
                asked.clear()
            }
            node.press()
            compose.runOnIdle {
                if (asked.size != 1) lost += "$button: $asked"
                asked.clear()
            }
        }
        for ((open, button) in listOf(
            null to "Import selected edition",
            null to "Import tracks separately",
            ImportWay.TAGS to "Import with these tags",
            ImportWay.LINK to "Import with this link",
            // The card below moves with them.
            null to "Try again",
        )) {
            compose.runOnIdle { state.value = state.value.copy(matchPickers = emptyMap()) }
            pause()
            picker(ways(open), isHeld = true)
            check(button)
        }
        val refusal = TransferRefusal(TransferRequest.IMPORT, "That release does not fit.")
        compose.runOnIdle { state.value = state.value.copy(transferRefusals = mapOf("Cold Frame.flac" to refusal)) }
        check("Import selected edition")
        assertEquals(emptyList<String>(), early)
        assertEquals("a meant press", emptyList<String>(), lost)
    }

    @Test
    @OptIn(ExperimentalTestApi::class)
    fun theFirstMatchThatCameInTakesTheFocusOfTheLineThatShowedThemAll() {
        show(nightGarden)
        picker(opened(matches(*(1..8).map { edition("r$it", title = "Edition $it") }.toTypedArray())))
        val line = compose.onNodeWithText("Show all 8 matches").performScrollTo()
        line.requestFocus().assertIsFocused().performKeyInput { pressKey(Key.Enter) }
        compose.onNodeWithText("Edition 6").assertIsFocused().assertIsDisplayed()
    }

    @Test
    fun aReleaseIsImportedOnlyOnceItIsPicked() {
        show(nightGarden)
        picker(opened(editions))
        compose.saveScreen("transfers-matches")
        compose.onAllNodes(isSelectable()).assertCountEquals(2)
        for (line in listOf("Studio edition\u00a0·", "4 of 5 tracks match", "Year and track list differ")) {
            compose.onAllNodesWithText(line, useUnmergedTree = true)[0].performScrollTo().assertIsDisplayed()
        }
        compose.onNodeWithText("Import selected edition").performScrollTo()
            .assertHeightIsAtLeast(48.dp).assertIsNotEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }

        compose.onAllNodes(isSelectable())[1].performScrollTo().performClick().assertIsSelected()
        compose.saveScreen("transfers-match-picked")
        compose.onNodeWithText("Import selected edition").performScrollTo().assertIsEnabled().press()
        val choice = FfiImportChoice.Candidate(dataSource = "MusicBrainz", id = "r2")
        compose.runOnIdle { assertEquals(listOf("import Cold Frame.flac $choice"), asked) }
    }

    @Test
    fun theOtherWaysToImportAreFoldedAndEachSendsWhatWasTyped() {
        show(nightGarden)
        picker(opened(editions))
        compose.onNodeWithText("Use a MusicBrainz link").assertDoesNotExist()
        compose.onNodeWithText("Other ways to import").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        compose.saveScreen("transfers-other-ways")
        holdEnds()
        compose.onNodeWithText("Use a MusicBrainz link").performScrollTo().performClick()
        holdEnds()
        val link = "https://musicbrainz.org/release/5f8c"
        compose.onNodeWithText("Import with this link").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithContentDescription("MusicBrainz release link or ID").performScrollTo().performTextInput(link)
        compose.onNodeWithText("Import with this link").performScrollTo().press()
        compose.onNodeWithText("Edit tags").performScrollTo().performClick()
        holdEnds()
        // One way is open at a time, and what was typed in the other stays.
        compose.onNodeWithText("Import with this link").assertDoesNotExist()
        compose.onNodeWithContentDescription("Artist / Album Artist (required)").performScrollTo()
            .performTextReplacement("Hollow Pines Trio")
        compose.saveScreen("transfers-edit-tags")
        compose.onNodeWithText("Import with these tags").performScrollTo().press()
        compose.onNodeWithText("Import tracks separately").performScrollTo().press()
        val tags = FfiImportChoice.AsIsWithTags("Hollow Pines Trio", "", "Night Garden", "Hollow Pines Trio", "2021")
        compose.runOnIdle {
            assertEquals(
                listOf(FfiImportChoice.MusicBrainz(link), tags, FfiImportChoice.AsSingletons)
                    .map { "import Cold Frame.flac $it" },
                asked,
            )
            assertEquals(link, state.value.matchPickers.getValue("Cold Frame.flac").draft?.link)
        }
    }

    @Test
    @Config(qualifiers = "de-w800dp-h1280dp-xhdpi")
    fun theButtonKeepsItsSizeThroughEverythingItSays() {
        show(nightGarden)
        // The sheet grows upwards, so what counts is the place beside the title.
        fun says(word: String): List<Dp> {
            val title = compose.onNodeWithText("Night Garden", useUnmergedTree = true).getUnclippedBoundsInRoot().top
            val button = compose.onNodeWithText(word).assertIsDisplayed().getUnclippedBoundsInRoot()
            return listOf(button.left, button.right, button.top - title, button.bottom - title)
        }
        val rest = says("Treffer wählen")
        picker(MatchPickerUiState(isFinding = true))
        assertEquals(rest, says("Treffer werden gesucht…"))
        picker(opened(matches()))
        assertEquals(rest, says("Treffer ausblenden"))
        compose.runOnIdle { state.value = listing(nightGarden.copy(importSent = true)) }
        assertEquals(rest, says("Wird importiert…"))
    }

    private fun top(text: String) =
        compose.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().positionInRoot.y

    @Test
    fun whyAChosenMatchWasRefusedStandsUnderTheButtonThatAskedAndTheChoiceStays() {
        show(nightGarden)
        val picked = opened(editions) { it.copy(picked = editions.candidates[1].key, asked = ImportWay.MATCH) }
        picker(picked)
        // At the lower edge of the sheet, so what comes under it is out of sight at first.
        compose.onNodeWithText("Import selected edition").performScrollTo()
        val refusal = TransferRefusal(TransferRequest.IMPORT, "That release does not fit.")
        compose.runOnIdle {
            state.value = state.value.copy(transferRefusals = mapOf("Cold Frame.flac" to refusal))
        }
        compose.waitForIdle()
        val reason = compose.onNodeWithText(refusal.reason).assertIsDisplayed()
        assertEquals(reason.fetchSemanticsNode().size.height.toFloat(), reason.fetchSemanticsNode().boundsInRoot.height)
        compose.saveScreen("transfers-match-refused")
        val order = listOf("Import selected edition", refusal.reason, "Other ways to import").map(::top)
        assertEquals(order.sorted(), order)
        compose.onAllNodes(isSelectable())[1].assertIsSelected()
        compose.onNodeWithText("Import selected edition").assertIsEnabled()

        // In another way, it stands under the button of that way.
        picker(opened(editions) { it.copy(waysOpen = true, openWay = ImportWay.LINK, link = "x", asked = ImportWay.LINK) })
        compose.onNodeWithText(refusal.reason).performScrollTo()
        val below = listOf("Import selected edition", "Import with this link", refusal.reason, "Edit tags").map(::top)
        assertEquals(below.sorted(), below)
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aReasonFromBeforeTheConnectionWasLostDoesNotMoveTheList() {
        val refusal = TransferRefusal(TransferRequest.STOP, "Something went wrong. Try again.")
        show(nightGarden, lowWater, copperSeason)
        val connected = state.value.copy(transferRefusals = mapOf("Kiln Weather.flac" to refusal))
        val snapshot = connected.transferSnapshot!!
        val without = snapshot.copy(connected = false, freshness = FfiFreshness.UNANSWERED)
        compose.runOnIdle { state.value = connected.copy(transferSnapshot = without) }
        compose.onNodeWithText("Night Garden").assertDoesNotExist()
        compose.runOnIdle { state.value = connected }
        compose.onNodeWithText("Transfers").assertIsDisplayed()
        compose.onNodeWithText(refusal.reason).assertExists().assertIsNotDisplayed()
    }

    @Test
    fun anImportOnItsWayLocksTheChoiceAndKeepsEveryLineInPlace() {
        show(nightGarden)
        picker(opened(editions) { it.copy(picked = editions.candidates[0].key, asked = ImportWay.MATCH) })
        val lines = listOf("Import selected edition", "Other ways to import", "Hide matches")
        val before = lines.map { compose.onNodeWithText(it, useUnmergedTree = true).getUnclippedBoundsInRoot() }
        compose.runOnIdle {
            state.value = state.value.copy(
                transferSnapshot = listing(nightGarden.copy(importSent = true)).transferSnapshot,
            )
        }
        compose.saveScreen("transfers-match-importing")
        val button = compose.onNodeWithText("Importing…").assertIsNotEnabled().getUnclippedBoundsInRoot()
        assertEquals(((before[0].top + before[0].bottom) / 2).value, ((button.top + button.bottom) / 2).value, 0.5f)
        for ((line, bounds) in lines.zip(before).drop(1)) {
            val now = compose.onNodeWithText(line, useUnmergedTree = true).getUnclippedBoundsInRoot()
            assertEquals(line, bounds.top.value, now.top.value, 0.5f)
        }
        compose.onNodeWithText("Importing…").performTouchInput { click() }
        compose.onAllNodes(isSelectable())[1].performScrollTo().assertIsNotEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
        // It can still be hidden.
        pause()
        compose.onNodeWithText("Hide matches").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(listOf("hide Cold Frame.flac"), asked) }
    }

    @Test
    fun matchesThatDidNotLoadAgainStayUnderTheirReason() {
        show(nightGarden)
        val picked = opened(editions) { it.copy(picked = editions.candidates[0].key) }
        picker(picked.copy(reloadRefusal = "Could not reach the server."))
        compose.saveScreen("transfers-matches-old")
        compose.onNodeWithText("Could not reach the server.").performScrollTo().assertIsDisplayed()
        compose.onAllNodes(isSelectable()).assertCountEquals(2)
        compose.onNodeWithText("Try again").assertHeightIsAtLeast(48.dp).performClick()
        compose.runOnIdle { assertEquals(listOf("match Cold Frame.flac"), asked) }
    }

    @Test
    fun aChoiceThatIsGoneWithEveryMatchIsSaidUnderTheFirstLine() {
        show(nightGarden)
        val left = opened(editions) { it.copy(picked = editions.candidates[1].key).refill(matches()) }
        val reason = "That match does not fit these files."
        compose.runOnIdle {
            state.value = state.value.copy(
                matchPickers = mapOf("Cold Frame.flac" to left),
                transferRefusals = mapOf("Cold Frame.flac" to TransferRefusal(TransferRequest.IMPORT, reason)),
            )
        }
        compose.saveScreen("transfers-choice-gone")
        val said = compose.onNodeWithText(reason).performScrollTo().assertIsDisplayed().getUnclippedBoundsInRoot()
        val first = compose.onNodeWithText("No automatic matches found.").getUnclippedBoundsInRoot()
        val label = compose.onNodeWithContentDescription("MusicBrainz release link or ID").getUnclippedBoundsInRoot()
        assertTrue("$first $said $label", first.top < said.top && said.bottom < label.top)
    }

    @Test
    fun theCardEndsAsFarBelowItsLastLineAfterARefusal() {
        show(nightGarden, lowWater)
        val chosen = opened(editions) { it.copy(picked = editions.candidates[1].key, asked = ImportWay.MATCH) }
        fun under(): Float {
            // The words of the row, and the heading 28 dp below the card.
            val next = compose.onNodeWithText("Failed", useUnmergedTree = true).performScrollTo().getUnclippedBoundsInRoot()
            val words = compose.onNodeWithText("Other ways to import", useUnmergedTree = true).getUnclippedBoundsInRoot()
            return (next.top - words.bottom).value - 28f
        }
        picker(chosen)
        val before = under()
        val refusal = TransferRefusal(TransferRequest.IMPORT, "That match does not fit these files.")
        compose.runOnIdle { state.value = state.value.copy(transferRefusals = mapOf("Cold Frame.flac" to refusal)) }
        compose.onNodeWithText(refusal.reason).performScrollTo().assertIsDisplayed()
        assertEquals(before, under(), 0.5f)
    }

    @Test
    fun theKeyOfTheKeyboardGoesToWhatIsMissingAndThenImports() {
        show(nightGarden)
        fun edited(change: (MatchDraft) -> MatchDraft) = picker(opened(editions) { change(it.copy(waysOpen = true)) })
        val whole = FfiImportTags("Hollow Pines", "", "Night Garden", "2021")
        fun year() = compose.onNodeWithContentDescription("Year (optional)").performScrollTo()
        edited { it.copy(openWay = ImportWay.TAGS, tags = whole.copy(album = " ")) }
        year().performClick().assertIsFocused().performImeAction()
        compose.onNodeWithContentDescription("Album title (required)").assertIsFocused()
        edited { it.copy(openWay = ImportWay.TAGS, tags = whole.copy(artist = "", album = null)) }
        year().performClick().performImeAction()
        compose.onNodeWithContentDescription("Artist / Album Artist (required)").assertIsFocused()
        edited { it.copy(openWay = ImportWay.LINK) }
        val link = compose.onNodeWithContentDescription("MusicBrainz release link or ID").performScrollTo()
        link.performClick().performImeAction()
        link.assertIsFocused()
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }

        edited { it.copy(openWay = ImportWay.TAGS, tags = whole) }
        year().performClick().performImeAction()
        compose.runOnIdle { assertEquals(1, asked.size) }
    }

    @Test
    fun aRecordingWithoutMatchesAsksForALinkFirst() {
        val single = group(
            "Low Water", FfiTransferSection.NEEDS_MATCH, item("Low Water", "Tidal Glass", FfiTransferState.NEEDS_MATCH),
        )
        show(single)
        picker(opened(matches(kind = FfiMatchKind.TRACK)), "Low Water.flac")
        compose.saveScreen("transfers-no-matches")
        compose.onAllNodes(isSelectable()).assertCountEquals(0)
        compose.onNodeWithContentDescription("MusicBrainz recording link or ID").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Import with this link").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithText("Other ways to import").performScrollTo().performClick()
        compose.onNodeWithText("Import tracks separately").assertDoesNotExist()
    }

    /** Five songs of one album: two in the library, one on its way, one that waits and one that failed. */
    private fun fiveSongs(): FfiTransferGroup {
        fun song(name: String, state: FfiTransferState, progress: Double = 100.0) =
            item(name, "Hollow Pines", state, "Night Garden", progress)
        val said = FfiSongResult.Problem(FfiTransferProblem.SOURCE_OFFLINE, "peer offline")
        return group(
            "Night Garden", FfiTransferSection.NEEDS_MATCH,
            song("Cold Frame", FfiTransferState.IN_LIBRARY), song("Greenhouse Radio", FfiTransferState.IN_LIBRARY),
            song("Moth Lantern", FfiTransferState.QUEUED, 0.0), song("Wisteria", FfiTransferState.NEEDS_MATCH),
            song("Last Frost", FfiTransferState.FAILED).copy(
                problem = FfiTransferProblem.SOURCE_OFFLINE,
                menu = listOf(FfiTransferAction.DETAILS, FfiTransferAction.REMOVE_FROM_LIST),
                details = noTransferDetails.copy(results = listOf(FfiTransferResult(said, listOf("Last Frost")))),
            ),
            notes = listOf(
                FfiTransferNote.AlreadyIn(2u), FfiTransferNote.StillDownloading(1u), FfiTransferNote.FailedSongs(1u),
            ),
        )
    }

    @Test
    fun aMixedAlbumCountsEverySongOnceAndAFailedOneHasItsOwnReasonAndDots() {
        show(fiveSongs())
        for (part in listOf("2 already in your library\u00a0·", "1 still downloading\u00a0·", "1 failed")) {
            compose.onNodeWithText(part).assertIsDisplayed()
        }
        compose.onNodeWithText("Night Garden").performClick()
        pause()
        compose.saveScreen("transfers-mixed-album")
        compose.onAllNodesWithText("In library").assertCountEquals(2)
        compose.onNodeWithText("The source went offline").performScrollTo().assertIsDisplayed()
        compose.onAllNodesWithContentDescription("More options for", substring = true).assertCountEquals(2)
        compose.onNodeWithContentDescription("More options for Last Frost").performScrollTo()
            .assertHeightIsAtLeast(48.dp).performClick()
        compose.focusSheet()
        compose.onNodeWithText("Remove from list").performClick()
        compose.runOnIdle { assertEquals(listOf("dismiss [Last Frost.flac]"), asked) }
        compose.onNodeWithContentDescription("More options for Last Frost").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details for Last Frost").assertIsDisplayed()
        compose.onNodeWithText("peer offline").assertIsDisplayed()
    }

    @Test
    fun aSongThatGoesOnToItsNextStateMovesNothing() {
        val album = fiveSongs()
        show(album)
        compose.onNodeWithText("Night Garden").performClick()
        compose.saveScreen("transfers-songs")
        // From the hairline above them, as the sheet grows upwards.
        fun places(): List<Float> = album.items.map { song ->
            val name = compose.onNodeWithText(song.title).performScrollTo().getUnclippedBoundsInRoot()
            name.top.value - compose.onNodeWithText("Cold Frame").getUnclippedBoundsInRoot().top.value
        }
        val names = places()
        // A name is in the middle of its row, but above a reason 9.75 dp higher.
        val steps = names.zipWithNext { above, below -> below - above }
        for ((step, expected) in steps.zip(listOf(52f, 52f, 52f, 42.25f))) assertEquals("$steps", expected, step, 0.5f)

        val places = listOf(
            FfiTransferState.DOWNLOADING, FfiTransferState.ORGANIZING, FfiTransferState.IN_LIBRARY, FfiTransferState.FAILED,
        ).map { next ->
            compose.runOnIdle {
                val moved = album.items.map { song ->
                    if (song.title == "Moth Lantern") song.copy(state = next, canCancel = next == FfiTransferState.DOWNLOADING) else song
                }
                state.value = listing(album.copy(items = moved))
            }
            next to places()
        }
        for ((next, now) in places) assertEquals("$next", names, now)
    }

    @Test
    fun theDotsOfASongStandCloseToItsState() {
        show(fiveSongs())
        compose.onNodeWithText("Night Garden").performClick()
        val word = compose.onNodeWithText("Failed").performScrollTo().getUnclippedBoundsInRoot()
        val target = compose.onNodeWithContentDescription("More options for Last Frost").assertHeightIsAtLeast(48.dp)
            .assertWidthIsAtLeast(48.dp).getUnclippedBoundsInRoot()
        // The dots end on the margin, 14 dp before the target does, and are 3.3 dp wide.
        val dots = target.right.value - 14f - 3.3f
        assertTrue("$word $target", dots - word.right.value in 16f..22f)
    }

    @Test
    fun theOtherWaysStandAsFarApartAsOnTheOtherClients() {
        show(nightGarden, lowWater)
        val names = listOf("Use a MusicBrainz link", "Edit tags", "Import tracks separately")
        fun rows() = names.map { compose.onNodeWithText(it).performScrollTo().getUnclippedBoundsInRoot() }
        fun gaps() = rows().zipWithNext { above, below -> (below.top - above.bottom).value }
        val open = opened(editions) { it.copy(waysOpen = true) }
        picker(open)
        assertEquals(listOf(4f, 4f), gaps())
        val nextSection = compose.onNodeWithText("Failed", useUnmergedTree = true).performScrollTo()
        val under = nextSection.getUnclippedBoundsInRoot().top - rows().last().bottom
        // The sections are 28 dp apart.
        assertEquals("under the last", 8f, under.value - 28f, 0.5f)

        // What belongs to a row stands closer to it than the next one.
        picker(open.copy(draft = open.draft?.copy(openWay = ImportWay.LINK)))
        val field = compose.onNodeWithContentDescription("MusicBrainz release link or ID")
            .performScrollTo().getUnclippedBoundsInRoot()
        // Its label is 19 dp high and 4 dp above it.
        assertEquals("form", 4f, (field.top - rows().first().bottom).value - 23f, 0.5f)
        val refusal = TransferRefusal(TransferRequest.IMPORT, "Something went wrong. Try again.")
        compose.runOnIdle {
            state.value = state.value.copy(
                matchPickers = mapOf("Cold Frame.flac" to open.copy(draft = open.draft?.copy(asked = ImportWay.TAGS))),
                transferRefusals = mapOf("Cold Frame.flac" to refusal),
            )
        }
        val reason = compose.onNodeWithText(refusal.reason).performScrollTo().getUnclippedBoundsInRoot()
        val (_, tags, separately) = rows()
        assertEquals("reason", 2f, (reason.top - tags.bottom).value, 0.5f)
        assertEquals("after it", 4f, (separately.top - reason.bottom).value, 0.5f)
    }

    @Test
    fun aFailedSongIsTriedAgainOnceByItself() {
        val failed = item("Last Frost", "Hollow Pines", FfiTransferState.FAILED, "Night Garden").copy(
            problem = FfiTransferProblem.NOT_ADDED, menu = listOf(FfiTransferAction.TRY_AGAIN, FfiTransferAction.DETAILS),
            details = noTransferDetails,
        )
        fun album(failed: FfiTransferItem) = group(
            "Night Garden", FfiTransferSection.FAILED,
            item("Cold Frame", "Hollow Pines", FfiTransferState.IN_LIBRARY, "Night Garden"), failed, kept = failed,
        )
        show(album(failed))
        compose.onNodeWithText("Night Garden").performClick()
        val tryAgain = {
            pause()
            compose.onNodeWithContentDescription("More options for Last Frost").performScrollTo().performClick()
            compose.focusSheet()
            compose.onAllNodesWithText("Try again").onLast()
        }
        tryAgain().performClick()
        val asksOnce = listOf("import Last Frost.flac ${FfiImportChoice.Auto}")
        compose.runOnIdle { assertEquals(asksOnce, asked) }
        compose.runOnIdle { state.value = listing(album(failed.copy(importSent = true)).copy(importSent = true)) }
        tryAgain().assertIsNotEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(asksOnce, asked) }
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun onANarrowGermanPhoneTheNameOfAFailedSongKeepsItsRoom() {
        show(fiveSongs())
        compose.onNodeWithText("Night Garden").performClick()
        val name = compose.onNodeWithText("Last Frost").performScrollTo().getUnclippedBoundsInRoot()
        compose.saveScreen("transfers-mixed-album-de-320")
        val word = compose.onAllNodesWithText("Fehlgeschlagen").onLast().getUnclippedBoundsInRoot()
        assertTrue("$name $word", name.right <= word.left || name.bottom <= word.top)
        assertTrue("in one line: $name", name.bottom - name.top < 30.dp)
    }

    /** Every word of the card is whole and ends where its card ends, with the tags open. */
    private fun assertPickerFits(name: String, import: String, fontScale: Float = 1f) {
        RuntimeEnvironment.setFontScale(fontScale)
        show(nightGarden)
        picker(
            opened(editions) {
                it.copy(picked = editions.candidates[1].key, waysOpen = true, openWay = ImportWay.TAGS)
            },
        )
        compose.saveScreen("transfers-picker-$name")
        val width = compose.activity.resources.configuration.screenWidthDp.toFloat()
        val isWord = SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult) and !hasSetTextAction()
        val words = compose.onAllNodes(isWord, useUnmergedTree = true)
        val title = compose.onAllNodesWithText("Night Garden", useUnmergedTree = true)[0].getUnclippedBoundsInRoot()
        val lines = mutableMapOf<String, Int>()
        repeat(words.fetchSemanticsNodes().size) { nth ->
            val node = words[nth].fetchSemanticsNode()
            val text = node.config[SemanticsProperties.Text].joinToString()
            val bounds = words[nth].getUnclippedBoundsInRoot()
            if (bounds.top < title.top) return@repeat
            assertTrue("$text ends at ${bounds.right} of $width", bounds.right.value <= width - 34f + 0.5f)
            assertTrue("$text starts at ${bounds.left}", bounds.left.value >= 34f - 0.5f)
            val layouts = mutableListOf<TextLayoutResult>()
            node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
            val layout = layouts.single()
            val longest = (0 until layout.lineCount).maxOf { layout.getLineRight(it) - layout.getLineLeft(it) }
            assertTrue("$text is cut: $longest of ${layout.size}", longest <= layout.size.width + 1f && !layout.didOverflowHeight)
            lines[text] = layout.lineCount
        }
        assertTrue("${lines.keys}", lines.size > 15)
        if (fontScale == 1f) assertEquals(import, 1, lines[import])
        compose.onNodeWithText(import).performScrollTo().assertHeightIsAtLeast(48.dp)
        compose.saveScreen("transfers-picker-$name-button")
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun thePickerFitsANarrowRussianPhone() = assertPickerFits("ru-320", "Импортировать выбранное")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun thePickerFitsANarrowRussianPhoneWithLargeText() =
        assertPickerFits("ru-320-large", "Импортировать выбранное", fontScale = 2f)

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun thePickerFitsANarrowGermanPhone() = assertPickerFits("de-320", "Auswahl importieren")

    @Test
    fun anImportThatIsOnItsWayIsNotSentAgain() {
        show(lowWater)
        compose.runOnIdle { state.value = listing(lowWater.copy(importSent = true)) }
        compose.saveScreen("transfers-importing")
        compose.onNodeWithText("Try again").assertDoesNotExist()
        compose.onNodeWithText("Importing…").assertIsDisplayed().performClick()
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
    }

    @Test
    fun aStoppedAlbumWaitsForTheServerAndItsRowSaysWhyThatWasRefused() {
        val songs = listOf("Kiln Weather.flac", "Low Furnace.flac")
        show(copperSeason)
        val ring = "Cancel album downloads: Copper Season"
        compose.runOnIdle { state.value = state.value.copy(stoppingTransfers = songs.toSet()) }
        compose.onNodeWithContentDescription(ring).assertIsNotEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }

        val refusal = TransferRefusal(TransferRequest.STOP, "Something went wrong. Try again.")
        compose.runOnIdle {
            state.value = state.value.copy(
                stoppingTransfers = emptySet(), transferRefusals = songs.associateWith { refusal },
            )
        }
        holdEnds()
        compose.saveScreen("transfers-stop-refused")
        compose.onNodeWithText(refusal.reason).assertIsDisplayed()
        compose.onNodeWithContentDescription(ring).performClick()
        compose.runOnIdle { assertEquals(listOf("stop [Kiln Weather, Low Furnace]"), asked) }
    }

    @Test
    fun aLossyServiceIsNamedOnTheLineOfTheArtist() {
        show(
            group(
                "Quiet Antenna", FfiTransferSection.IN_PROGRESS,
                item("Quiet Antenna", "Fen", FfiTransferState.DOWNLOADING, progress = 62.0),
                notes = listOf(FfiTransferNote.Downloading(62u)), percent = 62, lossyService = "YouTube Music",
            ),
        )
        compose.saveScreen("transfers-lossy")
        val mark = compose.onNodeWithText("LOSSY · YOUTUBE MUSIC", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val artist = compose.onNodeWithText("Fen", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals((artist.top + artist.bottom).value / 2, (mark.top + mark.bottom).value / 2, 0.5f)
        // Its words start 6 dp inside it.
        assertEquals(8f + 6f, (mark.left - artist.right).value, 0.6f)
        // The mark makes the row no higher.
        val note = compose.onNodeWithText("Downloading 62%", useUnmergedTree = true).getUnclippedBoundsInRoot()
        assertEquals(artist.bottom.value, note.top.value, 0.5f)
    }

    @Test
    fun theLinesOfARowStandAsFarApartAsOnTheOtherClients() {
        show(glasshouse)
        fun top(text: String) = compose.onNodeWithText(text, useUnmergedTree = true).getUnclippedBoundsInRoot().top.value
        assertEquals(20f, top("Mira Vale") - top("Glasshouse"), 0.5f)
        assertEquals(19.5f, top("The source went offline") - top("Mira Vale"), 0.5f)
    }

    @Test
    fun aRowKeepsTheFocusWhenTheOneAboveItLeavesTheCard() {
        val amber = group(
            "Amber", FfiTransferSection.IN_PROGRESS,
            item("Amber", "Senders", FfiTransferState.DOWNLOADING), notes = listOf(FfiTransferNote.Downloading(90u)),
        )
        show(amber, quietAntenna)
        val ring = compose.onNodeWithContentDescription("Cancel download: Quiet Antenna")
        ring.requestFocus()
        ring.assertIsFocused()
        compose.runOnIdle { state.value = listing(quietAntenna) }
        ring.assertIsFocused()
    }

    @Test
    fun aRowKeepsTheFocusWhenASectionComesAboveIt() {
        val loading = group(
            "Quiet Antenna", FfiTransferSection.IN_PROGRESS,
            item("Quiet Antenna", "Senders", FfiTransferState.DOWNLOADING),
        )
        show(loading)
        val stop = compose.onNodeWithContentDescription("Cancel download: Quiet Antenna")
        stop.requestFocus()
        compose.runOnIdle { state.value = listing(missing("Harbor Light", "Static Harbor"), loading) }
        stop.assertIsFocused()
    }

    @Test
    fun anOpenAlbumIsStillOpenAfterThePhoneIsTurned() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state.value = listing(copperSeason)
        val turned = StateRestorationTester(compose)
        turned.setContent { Sheet() }
        compose.focusSheet()
        compose.onNodeWithText("Copper Season").performClick()
        compose.onNodeWithText("Kiln Weather").assertExists()
        turned.emulateSavedInstanceStateRestore()
        compose.focusSheet()
        compose.onNodeWithText("Kiln Weather").assertExists()
    }

    private val sides = listOf("+w844dp-h390dp-land", "+w390dp-h844dp-port")

    private fun openInActivity() {
        compose.activityRule.scenario.onActivity { it.setContent { Sheet() } }
        compose.focusSheet()
    }

    private fun turnTo(side: String) {
        RuntimeEnvironment.setQualifiers(side)
        compose.activityRule.scenario.recreate()
        openInActivity()
    }

    /** The phone is turned as the system does it, each time with the list scrolled far down. */
    private fun assertTurnsWithoutHarm(scale: Float) {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        RuntimeEnvironment.setFontScale(scale)
        val harbor = missing("Harbor Light", "Static Harbor")
        val rest = arrayOf(copperSeason, *(1..12).map { nth ->
            val title = "Quiet Antenna $nth"
            group(title, FfiTransferSection.IN_PROGRESS, item(title, "Senders", FfiTransferState.DOWNLOADING))
        }.toTypedArray())
        fun turn(to: String) {
            turnTo(to)
            compose.onNodeWithText("Kiln Weather").assertExists()
        }
        fun scrollDown() = compose.onNodeWithText("Quiet Antenna 12").performScrollTo().assertIsDisplayed()

        state.value = listing(nightGarden, harbor, *rest)
        openInActivity()
        compose.onNodeWithText("Copper Season").performScrollTo().performClick()
        for (side in sides) {
            // During a review, which hands the focus to the next card as it ends.
            compose.runOnIdle { state.value = listing(nightGarden, harbor, *rest) }
            scrollDown()
            review(DiscardStep.Review("s1", files))
            turn(side)
            compose.onNodeWithText("Keep files").assertIsFocused()
            compose.runOnIdle { state.value = listing(harbor, *rest) }
            compose.focusSheet()
            val button = compose.onNodeWithText("Check library again")
            button.assertIsFocused()

            // Right after a song was found, and once its heading has the focus.
            val found = over("Harbor Light", "Static Harbor", FfiTransferState.IN_LIBRARY)
            scrollDown()
            compose.runOnUiThread { state.value = listing(*rest, found) }
            turn(side)
            compose.onNodeWithText("Completed").assert(!isFocused())
            compose.runOnIdle { state.value = listing(harbor, *rest) }
            button.requestFocus()
            scrollDown()
            compose.runOnIdle { state.value = listing(*rest, found) }
            compose.onNodeWithText("Completed").assertIsFocused()
            turn(side)
            compose.onNodeWithText("Completed").assert(!isFocused())
        }
    }

    @Test
    fun aTurnedPhoneKeepsTheLinkThatWasTyped() {
        state.value = listing(nightGarden).copy(matchPickers = mapOf("Cold Frame.flac" to opened(matches())))
        openInActivity()
        val field = compose.onNode(hasSetTextAction())
        field.performScrollTo().performTextInput("musicbrainz.org/release/r1")
        for (side in sides) {
            turnTo(side)
            field.performScrollTo().assert(hasText("musicbrainz.org/release/r1"))
        }
    }

    @Test
    fun aTurnedPhoneKeepsTheSheet() = assertTurnsWithoutHarm(1f)

    @Test
    fun aTurnedPhoneWithLargeTextKeepsTheSheet() = assertTurnsWithoutHarm(2f)

    @Test
    fun detailsOpenNothingByThemselvesAfterThePhoneIsTurned() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state.value = listing(quietAntenna, nightGarden)
        val turned = StateRestorationTester(compose)
        turned.setContent { Sheet() }
        compose.focusSheet()
        compose.onNodeWithText("Quiet Antenna").performClick()
        compose.focusSheet()
        turned.emulateSavedInstanceStateRestore()
        compose.focusSheet()
        compose.onNodeWithText("Details for Quiet Antenna").assertExists()

        compose.runOnIdle { state.value = listing(nightGarden) }
        turned.emulateSavedInstanceStateRestore()
        compose.focusSheet()
        compose.onNodeWithText("Details for Quiet Antenna").assertDoesNotExist()
        compose.runOnIdle { state.value = listing(quietAntenna, nightGarden) }
        compose.focusSheet()
        compose.onNodeWithText("Details for Quiet Antenna").assertDoesNotExist()
    }

    /** To its side and back. The activity is made anew, as on a phone. */
    private fun turnThePhone(check: () -> Unit) {
        val scale = compose.activity.resources.configuration.fontScale
        for (side in sides) {
            turnTo(side)
            assertEquals(scale, compose.activity.resources.configuration.fontScale)
            check()
        }
    }

    private fun assertTurningKeepsTheSheet() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state.value = listing(nightGarden, hollowLake, copperSeason, quietAntenna, paperLanterns)
        openInActivity()
        compose.onNodeWithText("Copper Season").performScrollTo().performClick()
        compose.onNodeWithText("Paper Lanterns").performScrollTo()
        turnThePhone {
            compose.onNodeWithText("Kiln Weather").assertExists()
            compose.onNodeWithText("Paper Lanterns").performScrollTo().assertIsDisplayed()
        }
        compose.onNodeWithContentDescription("More options for Hollow Lake").performScrollTo().performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        turnThePhone { compose.onNodeWithText("Details for Hollow Lake").assertExists() }
        assertEquals(emptyList<String>(), asked.filterNot { it == "diagnose j1" })
    }

    @Test
    fun theSheetStaysOpenWhenThePhoneIsTurned() = assertTurningKeepsTheSheet()

    @Test
    fun theSheetStaysOpenWhenThePhoneIsTurnedInLargeText() {
        RuntimeEnvironment.setFontScale(2f)
        assertTurningKeepsTheSheet()
    }

    /** A turned phone deletes nothing, and its red button waits as in a review that just opened. */
    private fun assertTurningDeletesNothing() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state.value = listing(nightGarden, hollowLake, copperSeason, quietAntenna, paperLanterns)
        openInActivity()
        review(DiscardStep.Review("s", files))
        val red = compose.onNodeWithText("Delete 4 files")
        turnThePhone {
            compose.onNodeWithText(files.last()).assertExists()
            compose.onNodeWithText("Keep files").assertIsFocused()
            ShadowSystemClock.advanceBy(Duration.ofMillis(100))
            red.performClick()
            assertEquals(emptyList<String>(), asked)
            ShadowSystemClock.advanceBy(Duration.ofMillis(600))
            red.performClick()
            assertEquals(listOf("confirm"), asked)
            asked.clear()
        }
        review(DiscardStep.Deleting(files))
        turnThePhone {
            compose.onNodeWithText("Keep files").assertIsNotEnabled()
            red.assertDoesNotExist()
        }
        review(DiscardStep.Left(3, files.take(1)))
        turnThePhone {
            ShadowSystemClock.advanceBy(Duration.ofMillis(100))
            compose.onNodeWithText("Close").performClick()
            assertEquals(emptyList<String>(), asked)
        }
        ShadowSystemClock.advanceBy(Duration.ofMillis(600))
        compose.onNodeWithText("Close").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Night Garden").assertExists()
        assertEquals(listOf("keep"), asked)
    }

    @Test
    fun turningThePhoneDeletesNothing() = assertTurningDeletesNothing()

    @Test
    fun turningThePhoneDeletesNothingInLargeText() {
        RuntimeEnvironment.setFontScale(2f)
        assertTurningDeletesNothing()
    }

    @Test
    fun aTypedLinkIsStillThereAfterThePhoneIsTurnedAndOnNoOtherDownload() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        val lowWater = item("Low Water", "Tidal Glass", FfiTransferState.NEEDS_MATCH)
        val pickers = mapOf("Cold Frame.flac" to opened(editions), "Low Water.flac" to opened(editions))
        fun open(item: String) = pickers.mapValues { (key, picker) ->
            val draft = state.value.matchPickers[key]?.draft ?: picker.draft
            MatchPickerUiState(draft?.copy(waysOpen = true, openWay = ImportWay.LINK), isOpen = key == item)
        }
        state.value = listing(nightGarden, group("Low Water", FfiTransferSection.NEEDS_MATCH, lowWater))
        state.value = state.value.copy(matchPickers = open("Cold Frame.flac"))
        val turned = StateRestorationTester(compose)
        turned.setContent { Sheet() }
        compose.focusSheet()
        val link = "https://musicbrainz.org/release/5f8c"
        val field = compose.onNodeWithContentDescription("MusicBrainz release link or ID")
        field.performScrollTo().performTextInput(link)

        turned.emulateSavedInstanceStateRestore()
        compose.focusSheet()
        field.performScrollTo().assertTextEquals(link)

        compose.runOnIdle { state.value = state.value.copy(matchPickers = open("Low Water.flac")) }
        field.performScrollTo().assertTextEquals("")
        compose.runOnIdle { state.value = state.value.copy(matchPickers = open("Cold Frame.flac")) }
        field.performScrollTo().assertTextEquals(link)
    }

    private fun assertMatchesStayWhenTurned(fontScale: Float) {
        RuntimeEnvironment.setFontScale(fontScale)
        state.value = listing(nightGarden)
        openInActivity()
        val second = opened(editions) { draft ->
            draft.copy(picked = draft.found.candidates[1].key, waysOpen = true, openWay = ImportWay.LINK)
        }
        compose.runOnIdle { state.value = state.value.copy(matchPickers = mapOf("Cold Frame.flac" to second)) }
        val link = "https://musicbrainz.org/release/5f8c"
        val field = compose.onNodeWithContentDescription("MusicBrainz release link or ID")
        field.performScrollTo().performTextInput(link)
        field.assertIsFocused()

        turnThePhone {
            compose.onNodeWithText("Hide matches").performScrollTo().assertIsDisplayed()
            compose.onAllNodes(isSelectable())[1].performScrollTo().assertIsSelected()
            field.performScrollTo().assertTextEquals(link)
            compose.onNodeWithText("Import with this link").performScrollTo().assertIsEnabled()
        }
        assertEquals(emptyList<String>(), asked)
    }

    @Test
    fun theMatchesStayOpenWithTheChoiceAndTheLinkWhenThePhoneIsTurnedThereAndBack() = assertMatchesStayWhenTurned(1f)

    @Test
    fun theMatchesStayOpenWithTheChoiceAndTheLinkWhenThePhoneIsTurnedWithLargeText() = assertMatchesStayWhenTurned(2f)

    /** With letters of twice their size, every word keeps to the lines of the list. */
    private fun assertLargeTextKeepsItsMargin(name: String, clear: String, cancelled: String) {
        RuntimeEnvironment.setFontScale(2f)
        show(nightSwim, paperLanterns)
        compose.saveScreen("large-$name")
        val sheet = compose.drawScreen()
        val width = sheet.width / 2f
        for (text in listOf(clear, cancelled)) {
            val shown = compose.onNodeWithText(text, useUnmergedTree = true).performScrollTo()
            val bounds = shown.getUnclippedBoundsInRoot()
            assertTrue("$text ends at ${bounds.right}", bounds.right.value <= width - 20f + 0.5f)
            val layouts = mutableListOf<TextLayoutResult>()
            shown.fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
            val layout = layouts.single()
            val longest = (0 until layout.lineCount).maxOf { layout.getLineRight(it) }
            assertTrue("$text is cut: $longest of ${layout.size}", longest <= layout.size.width + 1f && !layout.didOverflowHeight)
        }
        val title = compose.onNodeWithText("Night Swim", useUnmergedTree = true).performScrollTo()
        val layouts = mutableListOf<TextLayoutResult>()
        title.fetchSemanticsNode().config[SemanticsActions.GetTextLayoutResult].action?.invoke(layouts)
        assertTrue("lines of the title: ${layouts.single().lineCount}", layouts.single().lineCount <= 2)
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun largeGermanTextKeepsItsMargin() = assertLargeTextKeepsItsMargin("de", "Verlauf leeren", "Abgebrochen")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun largeRussianTextKeepsItsMargin() = assertLargeTextKeepsItsMargin("ru", "Очистить историю", "Отменено")

    @Test
    fun theReviewNamesEveryFileAndKeepsThemFirst() {
        show(nightGarden, paperLanterns)
        review(DiscardStep.Checking)
        review(DiscardStep.Review("s1", files))
        compose.saveScreen("review")
        compose.onNodeWithText("Delete 4 downloaded files for Night Garden?").assertIsDisplayed()
        files.forEach { compose.onNodeWithText(it).performScrollTo().assertIsDisplayed() }
        compose.onNodeWithText("Keep files").assertIsFocused().assertHeightIsAtLeast(48.dp)
        ShadowSystemClock.advanceBy(Duration.ofSeconds(1))
        compose.onNodeWithText("Delete 4 files").assertHeightIsAtLeast(48.dp).performClick()
        review(DiscardStep.Deleting(files))
        compose.onNodeWithText("Keep files").assertIsNotEnabled()
        compose.runOnIdle { assertEquals(listOf("confirm"), asked) }
    }

    @Test
    fun backKeepsTheFilesAndTheSheet() {
        show(nightGarden)
        review(DiscardStep.Review("s1", files))
        compose.runOnIdle {
            (ShadowDialog.getLatestDialog() as ComponentDialog).onBackPressedDispatcher.onBackPressed()
        }
        compose.onNodeWithText("Keep files").assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("keep"), asked) }
        compose.onNodeWithText("Night Garden").assertIsDisplayed()
    }

    @Test
    fun aDiscardedImportHandsFocusToTheNextOne() {
        val next = group(
            "Low Water", FfiTransferSection.NEEDS_MATCH, item("Low Water", "Tidal Glass", FfiTransferState.NEEDS_MATCH),
        )
        show(nightGarden, next)
        review(DiscardStep.Deleting(files))
        compose.runOnIdle { state.value = listing(next) }
        compose.focusSheet()
        compose.onNodeWithText("Choose match").assertIsFocused()
    }

    @Test
    fun whatIsLeftIsNamed() {
        show(nightGarden)
        review(DiscardStep.Left(3, files.take(1)))
        compose.saveScreen("review-left")
        compose.onNodeWithText("1 file could not be deleted").assertIsDisplayed()
        compose.onNodeWithText(files.first()).assertIsDisplayed()
        compose.onNodeWithText("Close").assertIsFocused()
        compose.onNodeWithText("Delete", substring = true).assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = "en-w800dp-h1280dp-xhdpi")
    fun onATabletTheButtonStandsBesideItsAlbum() {
        show(nightGarden, lowWater, quietAntenna, paperLanterns)
        compose.saveScreen("transfers-tablet")
        val album = compose.onNodeWithText("Night Garden").fetchSemanticsNode().boundsInRoot
        val button = compose.onAllNodesWithText("Choose match")[0].fetchSemanticsNode().boundsInRoot
        assertTrue("$album $button", button.left > album.right && button.top < album.bottom)
    }

    @Test
    @Config(qualifiers = "de-w800dp-h1280dp-xhdpi")
    fun onATabletAllButtonsStartOnOneLine() {
        show(nightGarden, missing("Harbor Light", "Static Harbor"), lowWater, glasshouse, byTouch = true)
        compose.saveScreen("library-tablet-de")
        val places = listOf(
            "Treffer wählen", "Mediathek erneut prüfen", "Erneut versuchen", "Aus der Liste entfernen",
        ).map { word -> compose.onNodeWithText(word).getUnclippedBoundsInRoot().let { it.left to it.right } }
        assertEquals("$places", 1, places.toSet().size)
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theConsequencesStayAboveTheActionsOnANarrowGermanPhone() {
        show(nightGarden, paperLanterns)
        compose.saveScreen("transfers-de-320")
        compose.onNodeWithText("In Mediathek").performScrollTo().assertIsDisplayed()
        review(DiscardStep.Review("s1", files))
        compose.saveScreen("review-de-320")
        val (keep, delete) = tops("Dateien behalten", "4 Dateien löschen")
        assertTrue("$keep $delete", keep < delete)
    }
}
