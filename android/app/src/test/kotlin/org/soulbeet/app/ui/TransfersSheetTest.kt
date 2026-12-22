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
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog
import org.soulbeet.app.AppUiState
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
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

    private fun item(title: String, artist: String, state: FfiTransferState, batch: String?) = FfiTransferItem(
        id = title, item = "$title.flac", source = "peer", backend = "slskd",
        batchId = batch, batchLabel = batch, title = title, artist = artist, state = state,
        statusLabel = state.name, progress = 100.0, speedBps = 0.0, sizeBytes = 1000uL,
        transferredBytes = 1000uL, error = null, skipReason = null, candidateCount = null,
        canRetry = state == FfiTransferState.NEEDS_MATCH, canCancel = false,
        canDiscard = state == FfiTransferState.NEEDS_MATCH,
        canClear = state == FfiTransferState.IN_LIBRARY || state == FfiTransferState.CANCELLED,
        canDismiss = state == FfiTransferState.FAILED,
        needsAttention = state == FfiTransferState.NEEDS_MATCH || state == FfiTransferState.FAILED,
        isActive = false,
    )

    private fun group(title: String, vararg items: FfiTransferItem): FfiTransferGroup {
        val kept = items.firstOrNull { it.canRetry }?.item
        val done = items.count { it.state == FfiTransferState.IN_LIBRARY }
        return FfiTransferGroup(
            groupId = title, batchId = title, label = title, title = title, artist = items.first().artist,
            items = items.toList(), progress = 100.0, activeCount = 0u,
            needsAttentionCount = items.count { it.needsAttention }.toUInt(),
            completedCount = done.toUInt(), totalCount = items.size.toUInt(),
            canPickMatch = kept != null, matchItemKey = kept, discardItemKey = kept,
            isHistory = items.all { it.canClear }, canDismiss = items.any { it.canDismiss },
            statusLabel = "",
        )
    }

    private val nightGarden = group(
        "Night Garden",
        *names.map { item(it, "Hollow Pines", FfiTransferState.NEEDS_MATCH, "Night Garden") }.toTypedArray(),
    )
    private val paperLanterns =
        group("Paper Lanterns", item("Paper Lanterns", "Static Harbor", FfiTransferState.IN_LIBRARY, null))

    private fun listing(vararg groups: FfiTransferGroup): AppUiState {
        val items = groups.flatMap { it.items }
        return AppUiState(
            transferSnapshot = FfiTransferSnapshot(
                connected = true, items = items, groups = groups.toList(),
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
                    onCancelTransfer = { id, _, _ -> asked += "cancel $id" },
                    onClearHistory = { asked += "clear $it" },
                    onDismissTransfers = { asked += "dismiss $it" },
                    onReviewDiscard = { item, title -> asked += "review $item $title" },
                    onCheckDiscardAgain = { asked += "check" },
                    onConfirmDiscard = { asked += "confirm" },
                    onCloseDiscardReview = {
                        asked += "keep"
                        state.value = state.value.copy(discardReview = null)
                    },
                    onOpenMatchPicker = { _, item -> asked += "match $item" },
                    onCloseMatchPicker = {},
                    onResolveImportChoice = { _, _ -> },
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

    @Test
    fun clearHistoryNamesTheFinishedSongsAndNoOther() {
        show(nightGarden, paperLanterns)
        save("transfers")
        compose.onNodeWithText("Hollow Pines · 4 tracks").assertIsDisplayed()
        names.forEach { compose.onNodeWithText(it).assertIsDisplayed() }
        compose.onNodeWithText("Clear history (1)").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        compose.runOnIdle { assertEquals(listOf("clear [Paper Lanterns.flac]"), asked) }
    }

    @Test
    fun anAlbumKeepsItsTotalAndItsFinishedSongsCanBeCleared() {
        val album = group(
            "Night Garden",
            item(names[0], "Hollow Pines", FfiTransferState.NEEDS_MATCH, "Night Garden"),
            item(names[1], "Hollow Pines", FfiTransferState.IN_LIBRARY, "Night Garden"),
            item(names[2], "Hollow Pines", FfiTransferState.CANCELLED, "Night Garden"),
        )
        show(album)
        save("transfers-partial")
        compose.onNodeWithText("1 of 3 songs").performScrollTo().assertIsDisplayed()
        compose.onNodeWithText("Clear history (2)").performClick()
        compose.runOnIdle { assertEquals(listOf("clear [Greenhouse Radio.flac, Moth Lantern.flac]"), asked) }
    }

    @Test
    fun withoutHistoryThereIsNothingToClear() {
        show(nightGarden, group("Glasshouse", item("Glasshouse", "Mira Vale", FfiTransferState.FAILED, null)))
        save("transfers-failed")
        compose.onAllNodesWithText("Clear history", substring = true).fetchSemanticsNodes().let {
            assertEquals(0, it.size)
        }
        compose.onNodeWithText("Remove from list").performScrollTo().performClick()
        compose.runOnIdle { assertEquals(listOf("dismiss [Glasshouse.flac]"), asked) }
    }

    @Test
    fun discardingIsOneMenuOfTheWholeImport() {
        show(nightGarden, paperLanterns)
        val menus = compose.onAllNodesWithContentDescription("More options for", substring = true)
        assertEquals(1, menus.fetchSemanticsNodes().size)
        compose.onNodeWithContentDescription("More options for Night Garden").performScrollTo().performClick()
        compose.focusSheet()
        save("menu")
        compose.onNodeWithText("Discard downloaded files…").performClick()
        compose.runOnIdle { assertEquals(listOf("review Cold Frame.flac Night Garden"), asked) }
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
        compose.runOnIdle { (ShadowDialog.getLatestDialog() as ComponentDialog).onBackPressedDispatcher.onBackPressed() }
        compose.onNodeWithText("Keep files").assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("keep"), asked) }
        compose.onNodeWithText("Night Garden").assertIsDisplayed()
    }

    @Test
    fun aDiscardedImportHandsFocusToTheNextOne() {
        val next = group("Tidal Glass", item("Low Water", "Mira Vale", FfiTransferState.NEEDS_MATCH, null))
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
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theConsequencesStayAboveTheActionsOnANarrowGermanPhone() {
        show(nightGarden, paperLanterns)
        save("transfers-de-320")
        review(DiscardStep.Review("s1", files))
        save("review-de-320")
        compose.onNodeWithText("Dateien behalten").assertIsDisplayed()
        compose.onNodeWithText("4 Dateien löschen").assertIsDisplayed()
    }
}
