package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.activity.ComponentDialog
import androidx.activity.compose.setContent
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.MatchPickerUiState
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.data.TransferImportController
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.TransferRequest
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiDiagnosisAttempt
import org.soulbeet.core.FfiDiagnosisEvent
import org.soulbeet.core.FfiDiagnosisFailure
import org.soulbeet.core.FfiDiagnosisSearch
import org.soulbeet.core.FfiDiagnosisStage
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchCandidate
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiRejectedFile
import org.soulbeet.core.FfiRejectedFor
import org.soulbeet.core.FfiRetryAdvice
import org.soulbeet.core.FfiSongResult
import org.soulbeet.core.FfiTrackFit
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
import java.io.File
import java.time.Duration

internal val noTransferDetails = FfiTransferDetails(
    results = emptyList(), service = null, sources = emptyList(), sizeBytes = 0uL, speedBps = 0.0,
    file = null, keptIn = null, output = null, jobId = null,
)

/** SOULBEET_SCREENSHOT_DIR saves the sheet and its review. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class TransfersSheetTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val state = mutableStateOf(AppUiState())
    private val asked = mutableListOf<String>()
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
        isActive = state in listOf(FfiTransferState.QUEUED, FfiTransferState.DOWNLOADING, FfiTransferState.ORGANIZING),
        isWaiting = false,
    )

    private fun group(
        title: String,
        section: FfiTransferSection,
        vararg items: FfiTransferItem,
        note: FfiTransferNote? = null,
        percent: Int = 100,
        kept: FfiTransferItem? = items.firstOrNull { it.state == FfiTransferState.NEEDS_MATCH },
        removable: List<String> = emptyList(),
        details: FfiTransferDetails = noTransferDetails,
        lossyService: String? = null,
    ) = FfiTransferGroup(
        groupId = title, batchId = title, isAlbum = items.size > 1, title = title, artist = items.first().artist,
        section = section, note = note, percent = percent.toUByte(), items = items.toList(),
        activeCount = items.count { it.isActive }.toUInt(),
        needsAttentionCount = items.count { it.needsAttention }.toUInt(),
        completedCount = items.count { it.state == FfiTransferState.IN_LIBRARY }.toUInt(),
        keptItem = kept?.item, importSent = false, lossyService = lossyService, removable = removable,
        stillDownloading = if (items.any { it.needsAttention }) items.count { it.canCancel }.toUInt() else 0u,
        main = when {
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
            note = FfiTransferNote.Problem(FfiTransferProblem.NOT_ADDED), kept = it,
        )
    }
    private val glasshouse = group(
        "Glasshouse", FfiTransferSection.FAILED, item("Glasshouse", "Mira Vale", FfiTransferState.FAILED),
        note = FfiTransferNote.Problem(FfiTransferProblem.SOURCE_OFFLINE), removable = listOf("Glasshouse.flac"),
    )
    private val quietAntenna = group(
        "Quiet Antenna", FfiTransferSection.IN_PROGRESS,
        item("Quiet Antenna", "Senders", FfiTransferState.DOWNLOADING, progress = 62.0),
        note = FfiTransferNote.Downloading(62u), percent = 62,
    )
    private val copperSeason = group(
        "Copper Season", FfiTransferSection.IN_PROGRESS,
        item("Brass Orchard", "Marrow Choir", FfiTransferState.IN_LIBRARY, "Copper Season"),
        item("Kiln Weather", "Marrow Choir", FfiTransferState.DOWNLOADING, "Copper Season", progress = 44.0),
        item("Low Furnace", "Marrow Choir", FfiTransferState.QUEUED, "Copper Season", progress = 0.0),
        note = FfiTransferNote.Downloading(48u), percent = 48,
    )
    private val paperLanterns = group(
        "Paper Lanterns", FfiTransferSection.COMPLETED,
        item("Paper Lanterns", "Static Harbor", FfiTransferState.IN_LIBRARY),
    )
    private val nightSwim = group(
        "Night Swim", FfiTransferSection.COMPLETED, item("Night Swim", "Tidal Glass", FfiTransferState.CANCELLED),
    )

    private fun listing(vararg groups: FfiTransferGroup): AppUiState {
        val items = groups.flatMap { it.items }
        return AppUiState(
            transferSnapshot = FfiTransferSnapshot(
                connected = true, items = items, groups = groups.toList(),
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
                onCloseMatchPicker = { asked += "hide" },
                onResolveImportChoice = { item, choice ->
                    asked += "import $item $choice"
                    imports?.import(item, choice)
                },
                onDiagnose = { jobId ->
                    asked += "diagnose $jobId"
                    diagnosis.await()
                },
            )
        }
    }

    private fun show(vararg groups: FfiTransferGroup) {
        // Buttons take focus for a keyboard or a remote only.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state.value = listing(*groups)
        compose.setContent {
            Sheet()
        }
        compose.focusSheet()
    }

    private fun review(step: DiscardStep) {
        compose.runOnIdle {
            state.value = state.value.copy(
                discardReview = DiscardReviewUiState("Cold Frame.flac", "Night Garden", step),
            )
        }
        compose.focusSheet()
    }

    private fun save(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        val bitmap = drawn()
        File(dir).mkdirs()
        File(dir, "android-$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    /** Robolectric gives every window the origin, so the menu and the dialog are put in place here. */
    private fun drawn(): Bitmap {
        compose.waitForIdle()
        return compose.runOnIdle {
            val views = WindowInspector.getGlobalWindowViews()
            val screen = views.maxBy { it.height }
            val bitmap = Bitmap.createBitmap(screen.width, screen.height, Bitmap.Config.ARGB_8888)
            val canvas = Canvas(bitmap)
            for (view in views) {
                val params = view.layoutParams as WindowManager.LayoutParams
                val isDialog = params.type == WindowManager.LayoutParams.TYPE_APPLICATION && view.height < screen.height
                if (isDialog) canvas.drawColor(0x99000000.toInt())
                canvas.save()
                if (isDialog) {
                    canvas.translate((screen.width - view.width) / 2f, (screen.height - view.height) / 2f)
                } else {
                    canvas.translate(params.x.toFloat(), params.y.toFloat())
                }
                view.draw(canvas)
                canvas.restore()
            }
            bitmap
        }
    }

    /** Where another colour starts among [size] pixels, in dp. */
    private fun edges(size: Int, colorAt: (Int) -> Int): List<Float> =
        (1 until size).filter { colorAt(it) != colorAt(it - 1) }.map { it / 2f }

    /** What the card of [title] shows is 14 dp from its edge on every side, and its button 14 dp below its row. */
    private fun assertOneMargin(title: String, button: String? = null) {
        val name = compose.onNodeWithText(title, useUnmergedTree = true).performScrollTo().getUnclippedBoundsInRoot()
        val sheet = drawn()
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
                note = FfiTransferNote.Downloading(71u), percent = 71,
            ) to null,
            group("Kiln Weather", FfiTransferSection.IN_PROGRESS, adding, note = FfiTransferNote.Adding) to null,
            paperLanterns to null,
        )
        show(*cards.map { it.first }.toTypedArray())
        for ((group, button) in cards) {
            compose.runOnIdle { state.value = listing(group) }
            assertOneMargin(group.title, button)
        }
    }

    private fun picker(state: MatchPickerUiState) = compose.runOnIdle {
        this.state.value = this.state.value.copy(matchPickerState = state)
    }

    private fun tops(vararg texts: String) =
        texts.map { compose.onNodeWithText(it).fetchSemanticsNode().positionInRoot.y }

    @Test
    fun everyDownloadIsUnderOneHeadingInTheOrderOfTheOtherClients() {
        show(nightGarden, lowWater, quietAntenna, paperLanterns, nightSwim)
        save("transfers-mixed")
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
    fun clearHistoryTakesWhatIsUnderCompletedAndNothingElse() {
        show(nightGarden, paperLanterns)
        save("transfers")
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
            note = FfiTransferNote.AlreadyIn(1u),
        )
        show(album)
        save("transfers-partial")
        compose.onNodeWithText("1 already in your library").assertIsDisplayed()
        compose.onNodeWithText("Completed").assertDoesNotExist()
        compose.onNodeWithText("Clear history").assertDoesNotExist()
        compose.onNodeWithText(names[0]).assertDoesNotExist()
        compose.onNodeWithText("Night Garden").performClick()
        save("transfers-songs")
        names.take(3).forEach { compose.onNodeWithText(it).performScrollTo().assertIsDisplayed() }
        compose.onNodeWithText("In library").assertIsDisplayed()
    }

    @Test
    fun withoutHistoryThereIsNothingToClear() {
        show(nightGarden, glasshouse)
        save("transfers-failed")
        compose.onNodeWithText("Clear history").assertDoesNotExist()
        compose.onNodeWithText("The source went offline").assertIsDisplayed()
        compose.onNodeWithText("Remove from list").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(listOf("dismiss [Glasshouse.flac]"), asked) }
    }

    @Test
    fun theRingOfAnAlbumStopsAllThatStillLoadsAndThatOfASongOnlyTheSong() {
        show(copperSeason)
        compose.onNodeWithContentDescription("Cancel album downloads: Copper Season")
            .assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("Copper Season").performClick()
        save("transfers-loading")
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
            item("Amber", "Senders", FfiTransferState.DOWNLOADING), note = FfiTransferNote.Downloading(90u),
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
            note = FfiTransferNote.Problem(FfiTransferProblem.SOURCE_OFFLINE),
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
            note = FfiTransferNote.Problem(FfiTransferProblem.SOURCE_OFFLINE),
            removable = listOf("Brass Orchard.flac"),
        )
        show(album, paperLanterns)
        save("transfers-failed-loading")
        compose.onNodeWithText("The source went offline ·").assertIsDisplayed()
        compose.onNodeWithText("3 still downloading").assertIsDisplayed()
        compose.onNodeWithContentDescription("More options for Copper Season").performClick()
        compose.focusSheet()
        save("menu-failed-loading")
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
            val sheet = drawn()
            val rows = (2 * line.top.value).toInt() until (2 * line.bottom.value).toInt()
            val icon = (1 until sheet.width).first { x -> rows.any { sheet.getPixel(x, it) != sheet.getPixel(0, it) } }
            assertEquals("icon of $heading", 20f, icon / 2f, 0.5f)
        }

        val album = group(
            "Night Garden", FfiTransferSection.NEEDS_MATCH,
            item(names[0], "Hollow Pines", FfiTransferState.NEEDS_MATCH, "Night Garden"),
            item(names[1], "Hollow Pines", FfiTransferState.IN_LIBRARY, "Night Garden"),
            note = FfiTransferNote.AlreadyIn(1u),
        )
        compose.runOnIdle { state.value = listing(album) }
        compose.onNodeWithText("Night Garden").performClick()
        val button = compose.onNodeWithText("Choose match").getUnclippedBoundsInRoot()
        val song = compose.onNodeWithText(names[1]).getUnclippedBoundsInRoot()
        val inLibrary = compose.onNodeWithText("In library").getUnclippedBoundsInRoot()
        val dots = compose.onNodeWithContentDescription("More options for Night Garden", useUnmergedTree = true)
            .getUnclippedBoundsInRoot()
        assertEquals(button.left.value, song.left.value, 0.5f)
        assertEquals(button.right.value, inLibrary.right.value, 0.5f)
        // The dots are 3.3 dp wide, in the middle of their icon.
        assertEquals(button.right.value, (dots.left + dots.right).value / 2 + 1.7f, 0.5f)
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
            override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice) = answer.await()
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
                save("transfers-files-gone")
                compose.onNodeWithText("Could not be added to your library").assertIsDisplayed()
                val reason = compose.onAllNodesWithText(
                    "The downloaded files are gone or have changed. Download the music again.",
                )
                if (reason.fetchSemanticsNodes().isEmpty()) unread += "$asks, list first: $listFirst"
                else reason[0].assertIsDisplayed()
                compose.runOnIdle { assertNull(state.value.matchPickerState) }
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
        save("menu")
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
        assertEquals("right edge of the menu", content.right.value, right, 0f)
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
        save("menu-failed")
        val order = tops("Choose match", "Import with current tags", "Details", "Discard downloaded files…")
        assertEquals(order.sorted(), order)
        compose.onNodeWithText("Choose match").performClick()
        picker(MatchPickerUiState(itemKey = "Low Water.flac"))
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
            note = FfiTransferNote.Problem(FfiTransferProblem.NOT_ADDED), kept = item(names[0], "", FfiTransferState.FAILED),
            details = FfiTransferDetails(
                results = listOf(
                    FfiTransferResult(FfiSongResult.Problem(FfiTransferProblem.NOT_ADDED, said), listOf(names[0])),
                    FfiTransferResult(FfiSongResult.InLibrary, listOf(names[1])),
                ),
                service = "Soulseek", sources = listOf("vinyl_attic"), sizeBytes = 64_000_000uL, speedBps = 0.0,
                file = null, keptIn = "/downloads/Night Garden", output = "Skipping.", jobId = null,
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
        save("details")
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
        note = FfiTransferNote.Problem(FfiTransferProblem.NOT_FOUND), lossyService = "YouTube Music",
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
        save("details-search")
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
        val finding = MatchPickerUiState(itemKey = "Cold Frame.flac")
        picker(finding)
        compose.onNodeWithText("Finding matches…").performClick()
        compose.runOnIdle { assertEquals(listOf("match Cold Frame.flac"), asked) }

        compose.runOnIdle {
            state.value = state.value.copy(
                matchPickerState = null,
                transferRefusals = mapOf(
                    "Cold Frame.flac" to TransferRefusal(TransferRequest.FIND_MATCHES, "Could not reach the server."),
                ),
            )
        }
        save("transfers-refused")
        compose.onNodeWithText("Could not reach the server.").assertIsDisplayed()
        compose.onNodeWithText("Choose match").assertIsDisplayed()

        val match = FfiMatchCandidate(
            dataSource = "MusicBrainz", id = "r1", artist = "Hollow Pines", title = "Night Garden", album = null,
            year = 2019u, country = "GB", disambig = null, perMille = 874u, differs = listOf("tracks"),
            lengthSecs = null, tracks = FfiTrackFit(matched = 4u, total = 5u, extraFiles = 0u),
        )
        picker(
            finding.copy(choices = FfiMatchChoices(FfiMatchKind.ALBUM, listOf(match), missingTags = false)),
        )
        save("transfers-matches")
        compose.onNodeWithText("Use").performScrollTo().performClick()
        compose.onNodeWithText("Hide matches").performScrollTo().performClick()
        compose.runOnIdle {
            val choice = FfiImportChoice.Candidate(dataSource = "MusicBrainz", id = "r1")
            assertEquals(listOf("match Cold Frame.flac", "import Cold Frame.flac $choice", "hide"), asked)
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
        val finding = MatchPickerUiState(itemKey = "Cold Frame.flac")
        picker(finding)
        assertEquals(rest, says("Treffer werden gesucht…"))
        picker(finding.copy(choices = FfiMatchChoices(FfiMatchKind.ALBUM, emptyList(), missingTags = false)))
        assertEquals(rest, says("Treffer ausblenden"))
        compose.runOnIdle { state.value = listing(nightGarden.copy(importSent = true)) }
        assertEquals(rest, says("Wird importiert…"))
    }

    @Test
    fun whyAChosenMatchWasRefusedStandsUnderIt() {
        val matches = listOf("Vinyl", "Cassette", "Acetate", "Shellac", "Bootleg").map { title ->
            FfiMatchCandidate(
                dataSource = "MusicBrainz", id = title, artist = "Hollow Pines", title = title, album = null,
                year = null, country = null, disambig = null, perMille = 874u, differs = emptyList(),
                lengthSecs = null, tracks = null,
            )
        }
        show(nightGarden)
        picker(
            MatchPickerUiState("Cold Frame.flac", FfiMatchChoices(FfiMatchKind.ALBUM, matches, missingTags = false)),
        )
        // At the lower edge of the sheet, so what comes under it is out of sight at first.
        compose.onAllNodesWithText("Use")[4].performScrollTo().performClick()
        val refusal = TransferRefusal(TransferRequest.IMPORT, "That release does not fit.")
        compose.runOnIdle {
            state.value = state.value.copy(transferRefusals = mapOf("Cold Frame.flac" to refusal))
        }
        compose.waitForIdle()
        val reason = compose.onNodeWithText(refusal.reason).assertIsDisplayed()
        assertEquals(reason.fetchSemanticsNode().size.height.toFloat(), reason.fetchSemanticsNode().boundsInRoot.height)
        save("transfers-match-refused")
        val order = listOf("Shellac", "Bootleg", refusal.reason, "MusicBrainz").map {
            compose.onNodeWithText(it, substring = true, useUnmergedTree = true).fetchSemanticsNode().positionInRoot.y
        }
        assertEquals(order.sorted(), order)
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aReasonFromBeforeTheConnectionWasLostDoesNotMoveTheList() {
        val refusal = TransferRefusal(TransferRequest.STOP, "Something went wrong. Try again.")
        show(nightGarden, lowWater, copperSeason)
        val connected = state.value.copy(transferRefusals = mapOf("Kiln Weather.flac" to refusal))
        val snapshot = connected.transferSnapshot!!
        compose.runOnIdle { state.value = connected.copy(transferSnapshot = snapshot.copy(connected = false)) }
        compose.onNodeWithText("Night Garden").assertDoesNotExist()
        compose.runOnIdle { state.value = connected }
        compose.onNodeWithText("Transfers").assertIsDisplayed()
        compose.onNodeWithText(refusal.reason).assertExists().assertIsNotDisplayed()
    }

    @Test
    fun anImportThatIsOnItsWayIsNotSentAgain() {
        show(lowWater)
        compose.runOnIdle { state.value = listing(lowWater.copy(importSent = true)) }
        save("transfers-importing")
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
        save("transfers-stop-refused")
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
                note = FfiTransferNote.Downloading(62u), percent = 62, lossyService = "YouTube Music",
            ),
        )
        save("transfers-lossy")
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
            item("Amber", "Senders", FfiTransferState.DOWNLOADING), note = FfiTransferNote.Downloading(90u),
        )
        show(amber, quietAntenna)
        val ring = compose.onNodeWithContentDescription("Cancel download: Quiet Antenna")
        ring.requestFocus()
        ring.assertIsFocused()
        compose.runOnIdle { state.value = listing(quietAntenna) }
        ring.assertIsFocused()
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

    /** In the same place each time, as the app does. What is saved is found by its place. */
    private fun openInTheActivity() {
        compose.runOnUiThread { compose.activity.setContent { Sheet() } }
        compose.focusSheet()
    }

    /** To its side and back. The activity is made anew, as on a phone. */
    private fun turnThePhone(check: () -> Unit) {
        val scale = compose.activity.resources.configuration.fontScale
        for (way in listOf("w844dp-h390dp-land", "w390dp-h844dp-port")) {
            RuntimeEnvironment.setQualifiers("+$way")
            compose.activityRule.scenario.recreate()
            openInTheActivity()
            assertEquals(scale, compose.activity.resources.configuration.fontScale)
            check()
        }
    }

    private fun assertTurningKeepsTheSheet() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state.value = listing(nightGarden, hollowLake, copperSeason, quietAntenna, paperLanterns)
        openInTheActivity()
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
        openInTheActivity()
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

    /** With letters of twice their size, every word keeps to the lines of the list. */
    private fun assertLargeTextKeepsItsMargin(name: String, clear: String, cancelled: String) {
        RuntimeEnvironment.setFontScale(2f)
        show(nightSwim, paperLanterns)
        save("large-$name")
        val sheet = drawn()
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
        save("review")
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
        save("review-left")
        compose.onNodeWithText("1 file could not be deleted").assertIsDisplayed()
        compose.onNodeWithText(files.first()).assertIsDisplayed()
        compose.onNodeWithText("Close").assertIsFocused()
        compose.onNodeWithText("Delete", substring = true).assertDoesNotExist()
    }

    @Test
    @Config(qualifiers = "en-w800dp-h1280dp-xhdpi")
    fun onATabletTheButtonStandsBesideItsAlbum() {
        show(nightGarden, lowWater, quietAntenna, paperLanterns)
        save("transfers-tablet")
        val album = compose.onNodeWithText("Night Garden").fetchSemanticsNode().boundsInRoot
        val button = compose.onAllNodesWithText("Choose match")[0].fetchSemanticsNode().boundsInRoot
        assertTrue("$album $button", button.left > album.right && button.top < album.bottom)
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theConsequencesStayAboveTheActionsOnANarrowGermanPhone() {
        show(nightGarden, paperLanterns)
        save("transfers-de-320")
        // No room for the words, so the check stands for them.
        compose.onNodeWithText("In Mediathek").assertDoesNotExist()
        compose.onNodeWithContentDescription("In Mediathek").performScrollTo().assertIsDisplayed()
        review(DiscardStep.Review("s1", files))
        save("review-de-320")
        val (keep, delete) = tops("Dateien behalten", "4 Dateien löschen")
        assertTrue("$keep $delete", keep < delete)
    }
}
