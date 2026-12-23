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
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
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
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.pressKey
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.test.platform.app.InstrumentationRegistry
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
import org.soulbeet.app.ConnectRemoteControlTest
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
import org.soulbeet.app.edition
import org.soulbeet.app.matches
import org.soulbeet.app.recording
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportTags
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiSongOffer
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
import java.io.File
import java.time.Duration

internal val noTransferDetails = FfiTransferDetails(
    results = emptyList(), service = null, sources = emptyList(), sizeBytes = 0uL, speedBps = 0.0,
    file = null, keptIn = null, output = null,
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
        songOffers: List<FfiSongOffer> = emptyList(),
        percent: Int = 100,
        kept: FfiTransferItem? = items.firstOrNull { it.state == FfiTransferState.NEEDS_MATCH },
        removable: List<String> = emptyList(),
        details: FfiTransferDetails = noTransferDetails,
        lossyService: String? = null,
    ) = FfiTransferGroup(
        groupId = title, batchId = title, isAlbum = items.size > 1, title = title, artist = items.first().artist,
        section = section, notes = notesOf(note, items.toList()), percent = percent.toUByte(), items = items.toList(),
        activeCount = items.count { it.isActive }.toUInt(),
        needsAttentionCount = items.count { it.needsAttention }.toUInt(),
        completedCount = items.count { it.state == FfiTransferState.IN_LIBRARY }.toUInt(),
        keptItem = kept?.item, importSent = false, lossyService = lossyService, removable = removable,
        songOffers = songOffers,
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

    /** What still downloads behind a song that waits is told as well. */
    private fun notesOf(first: FfiTransferNote?, items: List<FfiTransferItem>): List<FfiTransferNote> {
        val downloads = if (items.any { it.needsAttention }) items.count { it.canCancel } else 0
        val behind = FfiTransferNote.StillDownloading(downloads.toUInt()).takeIf { downloads > 0 }
        return listOfNotNull(first, behind)
    }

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

    /** As long as a listener needs to read what came, moved or became other words. */
    private fun pause() {
        compose.waitForIdle()
        ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        compose.mainClock.advanceTimeBy(500)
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

    private fun picker(state: MatchPickerUiState, item: String = "Cold Frame.flac") = compose.runOnIdle {
        this.state.value = this.state.value.copy(matchPickers = mapOf(item to state))
    }

    private val editions =
        matches(edition("r1"), edition("r2", disambig = "Tour CD", matched = 3, difference = "Year and track list differ"))

    private fun opened(found: FfiMatchChoices, change: (MatchDraft) -> MatchDraft = { it }) =
        MatchPickerUiState(change(MatchDraft.of(found)), isOpen = true)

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
            override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice, job: String?) = answer.await()
        }
        val context = InstrumentationRegistry.getInstrumentation().targetContext
        imports = TransferImportController(
            scope = CoroutineScope(Dispatchers.Unconfined),
            readState = { state.value },
            updateState = { transform -> state.value = transform(state.value) },
            coreProvider = { core },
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
                save("transfers-files-gone")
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
            note = FfiTransferNote.Problem(FfiTransferProblem.NOT_ADDED), kept = item(names[0], "", FfiTransferState.FAILED),
            details = FfiTransferDetails(
                results = listOf(
                    FfiTransferResult(FfiSongResult.Problem(FfiTransferProblem.NOT_ADDED, said), listOf(names[0])),
                    FfiTransferResult(FfiSongResult.InLibrary, listOf(names[1])),
                ),
                service = "Soulseek", sources = listOf("vinyl_attic"), sizeBytes = 64_000_000uL, speedBps = 0.0,
                file = null, keptIn = "/downloads/Night Garden", output = "Skipping.",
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
        save("transfers-refused")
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

    /** What the sheet has read out besides the reasons on its cards. Without words it is no stop. */
    private fun readOut(): List<String> {
        val isQuiet = SemanticsMatcher("is a live region that shows nothing") {
            SemanticsProperties.LiveRegion in it.config && SemanticsProperties.Text !in it.config
        }
        val said = compose.onNode(isQuiet).assertIsDisplayed().fetchSemanticsNode()
        return said.config.getOrElse(SemanticsProperties.ContentDescription) { emptyList() }
            .onEach { assertTrue("a stop without words", it.isNotEmpty()) }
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
        picker(opened(editions) { it.copy(picked = editions.candidates[0].key, waysOpen = true) })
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
            picker(ways(open))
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
        save("transfers-matches")
        compose.onAllNodes(isSelectable()).assertCountEquals(2)
        for (line in listOf("Studio edition ·", "4 of 5 tracks match", "Year and track list differ")) {
            compose.onAllNodesWithText(line, useUnmergedTree = true)[0].performScrollTo().assertIsDisplayed()
        }
        compose.onNodeWithText("Import selected edition").performScrollTo()
            .assertHeightIsAtLeast(48.dp).assertIsNotEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }

        compose.onAllNodes(isSelectable())[1].performScrollTo().performClick().assertIsSelected()
        save("transfers-match-picked")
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
        save("transfers-other-ways")
        compose.onNodeWithText("Use a MusicBrainz link").performScrollTo().performClick()
        val link = "https://musicbrainz.org/release/5f8c"
        compose.onNodeWithText("Import with this link").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithContentDescription("MusicBrainz release link or ID").performScrollTo().performTextInput(link)
        compose.onNodeWithText("Import with this link").performScrollTo().press()
        compose.onNodeWithText("Edit tags").performScrollTo().performClick()
        // One way is open at a time, and what was typed in the other stays.
        compose.onNodeWithText("Import with this link").assertDoesNotExist()
        compose.onNodeWithContentDescription("Artist / Album Artist (required)").performScrollTo()
            .performTextReplacement("Hollow Pines Trio")
        save("transfers-edit-tags")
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
        val refusal = TransferRefusal(TransferRequest.IMPORT, "That release does not fit.")
        compose.runOnIdle {
            state.value = state.value.copy(transferRefusals = mapOf("Cold Frame.flac" to refusal))
        }
        compose.onNodeWithText(refusal.reason).performScrollTo().assertIsDisplayed()
        save("transfers-match-refused")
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
        save("transfers-match-importing")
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
        save("transfers-matches-old")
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
        save("transfers-choice-gone")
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
        save("transfers-no-matches")
        compose.onAllNodes(isSelectable()).assertCountEquals(0)
        compose.onNodeWithContentDescription("MusicBrainz recording link or ID").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Import with this link").performScrollTo().assertIsNotEnabled()
        compose.onNodeWithText("Other ways to import").performScrollTo().performClick()
        compose.onNodeWithText("Import tracks separately").assertDoesNotExist()
    }

    /** Five songs of one album: two in the library, one on its way, one that waits and one that failed. */
    private fun mixedAlbum(): FfiTransferGroup {
        fun song(name: String, state: FfiTransferState, progress: Double = 100.0) =
            item(name, "Hollow Pines", state, "Night Garden", progress)
        val failed = song("Last Frost", FfiTransferState.FAILED)
        val said = FfiSongResult.Problem(FfiTransferProblem.SOURCE_OFFLINE, "peer offline")
        return group(
            "Night Garden", FfiTransferSection.NEEDS_MATCH,
            song("Cold Frame", FfiTransferState.IN_LIBRARY), song("Greenhouse Radio", FfiTransferState.IN_LIBRARY),
            song("Moth Lantern", FfiTransferState.QUEUED, 0.0), song("Wisteria", FfiTransferState.NEEDS_MATCH), failed,
        ).copy(
            notes = listOf(
                FfiTransferNote.AlreadyIn(2u), FfiTransferNote.StillDownloading(1u), FfiTransferNote.FailedSongs(1u),
            ),
            songOffers = listOf(
                FfiSongOffer(
                    item = failed.item, problem = FfiTransferProblem.SOURCE_OFFLINE,
                    menu = listOf(FfiTransferAction.DETAILS, FfiTransferAction.REMOVE_FROM_LIST),
                    details = noTransferDetails.copy(results = listOf(FfiTransferResult(said, listOf("Last Frost")))),
                ),
            ),
        )
    }

    @Test
    fun aMixedAlbumCountsEverySongOnceAndAFailedOneHasItsOwnReasonAndDots() {
        show(mixedAlbum())
        for (part in listOf("2 already in your library ·", "1 still downloading ·", "1 failed")) {
            compose.onNodeWithText(part).assertIsDisplayed()
        }
        compose.onNodeWithText("Night Garden").performClick()
        save("transfers-mixed-album")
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
        val album = mixedAlbum()
        show(album)
        compose.onNodeWithText("Night Garden").performClick()
        save("transfers-songs")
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
        show(mixedAlbum())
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
        val failed = item("Last Frost", "Hollow Pines", FfiTransferState.FAILED, "Night Garden")
        val album = group(
            "Night Garden", FfiTransferSection.FAILED,
            item("Cold Frame", "Hollow Pines", FfiTransferState.IN_LIBRARY, "Night Garden"), failed, kept = failed,
        ).copy(
            songOffers = listOf(
                FfiSongOffer(
                    item = failed.item, problem = FfiTransferProblem.NOT_ADDED,
                    menu = listOf(FfiTransferAction.TRY_AGAIN, FfiTransferAction.DETAILS), details = noTransferDetails,
                ),
            ),
        )
        show(album)
        compose.onNodeWithText("Night Garden").performClick()
        val tryAgain = {
            compose.onNodeWithContentDescription("More options for Last Frost").performScrollTo().performClick()
            compose.focusSheet()
            compose.onAllNodesWithText("Try again").onLast()
        }
        tryAgain().performClick()
        val asksOnce = listOf("import Last Frost.flac ${FfiImportChoice.Auto}")
        compose.runOnIdle { assertEquals(asksOnce, asked) }
        compose.runOnIdle { state.value = listing(album.copy(importSent = true)) }
        tryAgain().assertIsNotEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(asksOnce, asked) }
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun onANarrowGermanPhoneTheNameOfAFailedSongKeepsItsRoom() {
        show(mixedAlbum())
        compose.onNodeWithText("Night Garden").performClick()
        val name = compose.onNodeWithText("Last Frost").performScrollTo().getUnclippedBoundsInRoot()
        save("transfers-mixed-album-de-320")
        val word = compose.onAllNodesWithText("Fehlgeschlagen").onLast().getUnclippedBoundsInRoot()
        assertTrue("$name $word", name.right <= word.left)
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
        save("transfers-picker-$name")
        val width = drawn().width / 2f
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
        save("transfers-picker-$name-button")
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

    /** As the app does it, always from the same place, which is how what is saved finds its way back. */
    private fun fillActivity() {
        compose.runOnUiThread { compose.activity.setContent { Sheet() } }
        compose.focusSheet()
    }

    /** What the view model holds is in [state], as it outlives the activity. */
    private fun turnThereAndBack(isAsLeft: () -> Unit) {
        for (side in listOf("w844dp-h390dp-land", "w390dp-h844dp-port")) {
            RuntimeEnvironment.setQualifiers("+$side")
            compose.activityRule.scenario.recreate()
            fillActivity()
            isAsLeft()
        }
        assertEquals(emptyList<String>(), asked)
    }

    private fun assertMatchesStayWhenTurned(fontScale: Float) {
        RuntimeEnvironment.setFontScale(fontScale)
        state.value = listing(nightGarden)
        fillActivity()
        val second = opened(editions) { draft ->
            draft.copy(picked = draft.found.candidates[1].key, waysOpen = true, openWay = ImportWay.LINK)
        }
        compose.runOnIdle { state.value = state.value.copy(matchPickers = mapOf("Cold Frame.flac" to second)) }
        val link = "https://musicbrainz.org/release/5f8c"
        val field = compose.onNodeWithContentDescription("MusicBrainz release link or ID")
        field.performScrollTo().performTextInput(link)
        field.assertIsFocused()

        turnThereAndBack {
            compose.onNodeWithText("Hide matches").performScrollTo().assertIsDisplayed()
            compose.onAllNodes(isSelectable())[1].performScrollTo().assertIsSelected()
            field.performScrollTo().assertTextEquals(link)
            compose.onNodeWithText("Import with this link").performScrollTo().assertIsEnabled()
        }
    }

    @Test
    fun theMatchesStayOpenWithTheChoiceAndTheLinkWhenThePhoneIsTurnedThereAndBack() = assertMatchesStayWhenTurned(1f)

    @Test
    fun theMatchesStayOpenWithTheChoiceAndTheLinkWhenThePhoneIsTurnedWithLargeText() = assertMatchesStayWhenTurned(2f)

    private fun assertDetailsStayWhenTurned(fontScale: Float) {
        RuntimeEnvironment.setFontScale(fontScale)
        state.value = listing(copperSeason, nightGarden, quietAntenna)
        fillActivity()
        compose.onNodeWithText("Quiet Antenna").performScrollTo().performClick()
        compose.onNodeWithText("Details for Quiet Antenna").assertIsDisplayed()

        turnThereAndBack { compose.onNodeWithText("Details for Quiet Antenna").assertIsDisplayed() }
    }

    @Test
    fun theDetailsStayOpenWhenThePhoneIsTurnedThereAndBack() = assertDetailsStayWhenTurned(1f)

    @Test
    fun theDetailsStayOpenWhenThePhoneIsTurnedWithLargeText() = assertDetailsStayWhenTurned(2f)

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
