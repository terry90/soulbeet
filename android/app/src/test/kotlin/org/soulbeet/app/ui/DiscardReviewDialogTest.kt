package org.soulbeet.app.ui

import android.content.Context
import android.view.inspector.WindowInspector
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.TouchInjectionScope
import androidx.compose.ui.test.click
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.R
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DiscardReviewDialog

/** Where the buttons of the review stand on the screen, whatever the server answers. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class DiscardReviewDialogTest {
    @get:Rule val compose = createComposeRule()
    private val context = ApplicationProvider.getApplicationContext<Context>()
    private val step = mutableStateOf<DiscardStep>(DiscardStep.Checking)
    private val asked = mutableListOf<String>()
    private var title = "Night Garden"

    private fun files(count: Int) = List(count) { "${it + 1} Low Water.flac" }

    private fun open() {
        compose.setContent {
            SoulbeetTheme {
                DiscardReviewDialog(
                    review = DiscardReviewUiState("Low Water.flac", title, step.value),
                    isHeld = false,
                    onCheckAgain = { asked += "check" },
                    onConfirm = { asked += "delete" },
                    onClose = { asked += "keep" },
                )
            }
        }
        compose.focusSheet()
    }

    private fun go(next: DiscardStep) {
        compose.runOnIdle { step.value = next }
        compose.waitForIdle()
    }

    /** Robolectric gives every window the origin, a phone puts the dialog in the middle. */
    private fun dialogTop(): Float = compose.runOnIdle {
        (context.resources.displayMetrics.heightPixels - WindowInspector.getGlobalWindowViews().last().height) / 2f
    }

    private fun place(label: SemanticsMatcher): Rect =
        compose.onNode(hasClickAction() and label).fetchSemanticsNode().boundsInWindow.translate(0f, dialogTop())

    private fun place(vararg labels: Int): Rect =
        place(labels.map { hasText(context.getString(it)) }.reduce { one, other -> one or other })

    private fun confirm(files: Int): Rect {
        val label = if (files == 0) {
            context.getString(R.string.downloads_discard_none_confirm)
        } else {
            context.resources.getQuantityString(R.plurals.downloads_discard_confirm, files, files)
        }
        return place(hasText(label))
    }

    private fun keep() = place(R.string.downloads_discard_keep, R.string.android_common_close)

    private fun touch(at: Offset, gesture: TouchInjectionScope.(Offset) -> Unit) {
        val inDialog = at - Offset(0f, dialogTop())
        compose.onAllNodes(isRoot()).onLast().performTouchInput { gesture(inDialog) }
        compose.waitForIdle()
    }

    private fun press(at: Offset) = touch(at) { click(it) }

    /** Until a press is not the second half of a double one any more. */
    private fun waitOut() = ShadowSystemClock.advanceBy(Duration.ofMillis(600))

    /** Low and to the right, where a red button that takes the place comes up. */
    private val Rect.lowRight get() = Offset(left + width * 0.75f, top + height * 0.95f)

    private fun assertOnScreen(button: Rect) {
        assertTrue("$button", button.height >= 48 * context.resources.displayMetrics.density)
        assertTrue("$button", button.top >= 0 && button.bottom <= context.resources.displayMetrics.heightPixels)
    }

    private fun assertKeepFilesStandsStill() {
        open()
        val steps = mapOf(
            "no file" to DiscardStep.Review("s", files(0)),
            "1 file" to DiscardStep.Review("s", files(1)),
            "4 files" to DiscardStep.Review("s", files(4)),
            "120 files" to DiscardStep.Review("s", files(120)),
            "changed" to DiscardStep.Changed,
            "deleting" to DiscardStep.Deleting(files(4)),
            "no answer" to DiscardStep.Unconfirmed,
            "refused" to DiscardStep.Refused(unreachable = false),
            "offline" to DiscardStep.Refused(unreachable = true),
        )
        val checking = keep()
        assertOnScreen(checking)
        val places = mutableMapOf<String, String>()
        val pressedOther = mutableListOf<String>()
        for ((name, answer) in steps) {
            go(DiscardStep.Checking)
            go(answer)
            places[name] = keep().toString()
            if (answer is DiscardStep.Review) assertOnScreen(confirm(answer.files.size))
            asked.clear()
            waitOut()
            press(checking.lowRight)
            asked.filter { it != "keep" }.forEach { pressedOther += "$name: $it" }
        }
        assertEquals(
            "[]\n" + steps.keys.joinToString("\n") { "$it $checking" },
            "$pressedOther\n" + places.entries.joinToString("\n") { (name, place) -> "$name $place" },
        )
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun keepFilesStandsStillOnANarrowPhone() = assertKeepFilesStandsStill()

    @Test
    fun keepFilesStandsStillOnAPhone() = assertKeepFilesStandsStill()

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun keepFilesStandsStillOnANarrowGermanPhone() = assertKeepFilesStandsStill()

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun keepFilesStandsStillInLargeGermanText() {
        RuntimeEnvironment.setFontScale(2f)
        assertKeepFilesStandsStill()
    }

    @Test
    @Config(qualifiers = "de-w844dp-h390dp-land-xhdpi")
    fun keepFilesStandsStillOnAPhoneOnItsSide() = assertKeepFilesStandsStill()

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun keepFilesStandsStillOnANarrowRussianPhone() = assertKeepFilesStandsStill()

    @Test
    @Config(qualifiers = "de-w568dp-h320dp-land-xhdpi")
    fun keepFilesStandsStillOnASmallGermanPhoneOnItsSide() = assertKeepFilesStandsStill()

    @Test
    @Config(qualifiers = "ru-w568dp-h320dp-land-xhdpi")
    fun keepFilesStandsStillOnASmallRussianPhoneOnItsSide() = assertKeepFilesStandsStill()

    /** The review opens by a press on a menu entry that lies where the red button comes up. */
    @Test
    fun aSecondPressWhereTheMenuEntryStoodDeletesNothing() {
        val review = mutableStateOf<DiscardStep?>(DiscardStep.Review("s", files(4)))
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxSize().clickable { review.value = DiscardStep.Review("s", files(4)) })
                review.value?.let {
                    DiscardReviewDialog(
                        review = DiscardReviewUiState("Low Water.flac", "Night Garden", it),
                        isHeld = false,
                        onCheckAgain = {},
                        onConfirm = { asked += "delete" },
                        onClose = { asked += "keep" },
                    )
                }
            }
        }
        compose.focusSheet()
        val red = confirm(4).center
        compose.runOnIdle { review.value = null }
        compose.focusSheet()

        press(red)
        compose.focusSheet()
        ShadowSystemClock.advanceBy(Duration.ofMillis(100))
        press(red)
        assertEquals(emptyList<String>(), asked)
        waitOut()
        press(red)
        assertEquals(listOf("delete"), asked)
    }

    @Test
    fun closeStandsAloneAtTheEndAndIsNoSecondPressOnDelete() = assertCloseStandsAlone()

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun closeStandsOnTheLastLineWhereTheButtonsHadALineEach() = assertCloseStandsAlone()

    /** In a phone's full width where Delete was, as nothing can be deleted any more. */
    private fun assertCloseStandsAlone() {
        open()
        val whole = compose.onNodeWithText(context.getString(R.string.downloads_discard_checking))
            .fetchSemanticsNode().boundsInWindow.left
        for (last in listOf(DiscardStep.Left(1, files(2)), DiscardStep.Gone, DiscardStep.Unsupported)) {
            go(DiscardStep.Review("s", files(4)))
            waitOut()
            val red = confirm(4)
            press(red.center)
            go(DiscardStep.Deleting(files(4)))
            // The answer takes longer than a press has to wait, which counts from the answer.
            ShadowSystemClock.advanceBy(Duration.ofMillis(700))
            go(last)
            asked.clear()
            val close = keep()
            val width = context.resources.displayMetrics.widthPixels
            assertEquals("$last", whole, close.left, 1f)
            assertEquals("$last", width - whole, close.right, 1f)
            assertEquals("$last", red.bottom, close.bottom, 1f)
            ShadowSystemClock.advanceBy(Duration.ofMillis(100))
            press(close.center)
            assertEquals("$last", emptyList<String>(), asked)
            waitOut()
            press(close.center)
            assertEquals("$last", listOf("keep"), asked)
        }
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theFirstFileIsInSightUnderALongTitleInLargeText() {
        RuntimeEnvironment.setFontScale(2f)
        title = "The Rise and Fall of Ziggy Stardust and the Spiders from Mars (2012 Remaster)"
        open()
        go(DiscardStep.Review("s", files(4)))
        compose.onNodeWithText("4 Low Water.flac").performScrollTo()
        val seen = compose.onNodeWithText("4 Low Water.flac").fetchSemanticsNode().boundsInWindow
        val list = compose.onNode(hasScrollAction()).fetchSemanticsNode().boundsInWindow
        // At least two rows are seen at once, so the list can be read.
        assertTrue("$list", list.height >= 2 * 48 * context.resources.displayMetrics.density)
        assertTrue("$seen $list", seen.height > 0 && seen.bottom <= list.bottom)
        assertOnScreen(confirm(4))
    }

    /** "Keep files" while the files are checked, and again when they are listed. */
    private fun assertKeepingTwiceDeletesNothing() {
        open()
        val pressed = mutableMapOf<Int, List<String>>()
        for (count in listOf(0, 1, 4)) {
            go(DiscardStep.Checking)
            asked.clear()
            val at = keep().lowRight
            press(at)
            // The answer comes under the finger.
            touch(at) { down(it) }
            go(DiscardStep.Review("s", files(count)))
            touch(at) { up() }
            press(at)
            pressed[count] = asked.toList()
        }
        assertEquals(listOf(0, 1, 4).associateWith { listOf("keep", "keep", "keep") }, pressed)
    }

    @Test
    fun keepFilesTwiceDeletesNothing() = assertKeepingTwiceDeletesNothing()

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun keepFilesTwiceDeletesNothingOnANarrowPhone() = assertKeepingTwiceDeletesNothing()

    private fun assertCheckingAgainTwiceDeletesNothing() {
        open()
        val pressed = mutableMapOf<String, List<String>>()
        for (cause in listOf(DiscardStep.Refused(unreachable = true), DiscardStep.Unconfirmed)) {
            for (count in listOf(0, 1, 4)) {
                go(cause)
                asked.clear()
                val again = place(R.string.downloads_discard_check_again).lowRight
                press(again)
                go(DiscardStep.Checking)
                go(DiscardStep.Review("s", files(count)))
                press(again)
                pressed["$cause, $count"] = asked.toList()
            }
        }
        assertEquals(pressed.mapValues { listOf("check") }, pressed)
    }

    @Test
    fun checkingAgainTwiceDeletesNothing() = assertCheckingAgainTwiceDeletesNothing()

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun checkingAgainTwiceDeletesNothingOnANarrowPhone() = assertCheckingAgainTwiceDeletesNothing()
}
