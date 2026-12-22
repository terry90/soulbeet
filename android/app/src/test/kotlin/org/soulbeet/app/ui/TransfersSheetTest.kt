package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.activity.ComponentDialog
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MatchPickerUiState
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchCandidate
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiTrackFit
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferNote
import org.soulbeet.core.FfiTransferProblem
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import java.io.File

/** SOULBEET_SCREENSHOT_DIR saves the sheet and its review. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class TransfersSheetTest {
    @get:Rule val compose = createComposeRule()

    private val state = mutableStateOf(AppUiState())
    private val asked = mutableListOf<String>()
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
    ) = FfiTransferGroup(
        groupId = title, batchId = title, isAlbum = items.size > 1, title = title, artist = items.first().artist,
        section = section, note = note, percent = percent.toUByte(), items = items.toList(),
        activeCount = items.count { it.isActive }.toUInt(),
        needsAttentionCount = items.count { it.needsAttention }.toUInt(),
        completedCount = items.count { it.state == FfiTransferState.IN_LIBRARY }.toUInt(),
        keptItem = kept?.item, canImport = kept != null, removable = removable,
        stillDownloading = if (items.any { it.needsAttention }) items.count { it.canCancel }.toUInt() else 0u,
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

    private fun show(vararg groups: FfiTransferGroup) {
        // Buttons take focus for a keyboard or a remote only.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state.value = listing(*groups)
        compose.setContent {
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
                    onFindMatches = { asked += "match $it" },
                    onCloseMatchPicker = { asked += "hide" },
                    onResolveImportChoice = { item, choice -> asked += "import $item $choice" },
                )
            }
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

    /** Robolectric gives every window the origin, so the menu and the dialog are put in place here. */
    private fun save(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        compose.waitForIdle()
        compose.runOnIdle {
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
            File(dir).mkdirs()
            File(dir, "android-$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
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
        compose.onNodeWithContentDescription("Cancel album downloads").assertHeightIsAtLeast(48.dp).performClick()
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
        compose.onNodeWithText("The source went offline · 3 still downloading").assertIsDisplayed()
        compose.onNodeWithContentDescription("More options for Copper Season").performClick()
        compose.focusSheet()
        save("menu-failed-loading")
        compose.onNodeWithText("Discard downloaded files…").assertDoesNotExist()
        compose.onNodeWithText("Cancel album downloads").performClick()
        compose.runOnIdle { assertEquals(listOf("stop [Kiln Weather, Low Furnace, Salt Lamp]"), asked) }
    }

    @Test
    fun whatARowShowsStartsAndEndsOnTheSameLines() {
        val album = group(
            "Night Garden", FfiTransferSection.NEEDS_MATCH,
            item(names[0], "Hollow Pines", FfiTransferState.NEEDS_MATCH, "Night Garden"),
            item(names[1], "Hollow Pines", FfiTransferState.IN_LIBRARY, "Night Garden"),
            note = FfiTransferNote.AlreadyIn(1u),
        )
        show(album)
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

        compose.onNodeWithContentDescription("More options for Night Garden").performClick()
        compose.focusSheet()
        compose.onNodeWithText("Import with current tags").performClick()
        compose.runOnIdle { assertEquals("import Cold Frame.flac ${FfiImportChoice.AsIs}", asked.last()) }
    }

    @Test
    fun theButtonSaysWhatItDoesUntilTheMatchesAreOpen() {
        show(nightGarden)
        compose.onNodeWithText("Choose match").assertHeightIsAtLeast(48.dp).performClick()
        val finding = MatchPickerUiState(itemKey = "Cold Frame.flac", loading = true)
        picker(finding)
        compose.onNodeWithText("Finding matches…").performClick()
        compose.runOnIdle { assertEquals(listOf("match Cold Frame.flac"), asked) }

        picker(finding.copy(loading = false, error = "Could not reach the server. Check your connection."))
        save("transfers-refused")
        compose.onNodeWithText("Could not reach the server. Check your connection.").assertIsDisplayed()
        compose.onNodeWithText("Choose match").assertIsDisplayed()

        val match = FfiMatchCandidate(
            dataSource = "MusicBrainz", id = "r1", artist = "Hollow Pines", title = "Night Garden", album = null,
            year = 2019u, country = "GB", disambig = null, perMille = 874u, differs = listOf("tracks"),
            lengthSecs = null, tracks = FfiTrackFit(matched = 4u, total = 5u, extraFiles = 0u),
        )
        picker(
            finding.copy(
                loading = false,
                choices = FfiMatchChoices(FfiMatchKind.ALBUM, listOf(match), missingTags = false),
            ),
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
