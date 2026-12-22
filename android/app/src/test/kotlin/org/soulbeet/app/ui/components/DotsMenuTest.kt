package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Edit
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertHeightIsEqualTo
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.theme.SoulbeetTheme

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-mdpi")
class DotsMenuTest {
    @get:Rule val compose = createComposeRule()

    private val done = mutableListOf<String>()

    /** Where a menu of 224 x 300 goes on a phone whose player and tabs start at 724, and if it fits. */
    private fun place(dots: IntRect, fromEnd: Int = 0, height: Int = 844): Pair<IntOffset, Boolean> {
        var fits = false
        val place = MenuPlace(
            window = { IntSize(390, height) }, margin = 16, gap = 4, fromEnd = fromEnd, top = 24, end = 120,
            onPlaced = { fits = it },
        )
        // The window Android hands over leaves out the bars, so it must not be used.
        val at = place.calculatePosition(dots, IntSize(1, 1), LayoutDirection.Ltr, IntSize(224, 300))
        return at to fits
    }

    @Test
    fun aMenuOpensUnderItsCircleAndEndsWithIt() {
        assertEquals(IntOffset(126, 252) to true, place(IntRect(302, 200, 350, 248)))
    }

    @Test
    fun dotsWithoutACircleGiveTheirLastDotAsTheEdgeAndAMenuNeverLeavesThePage() {
        assertEquals(IntOffset(104, 252) to true, place(IntRect(302, 200, 350, 248), fromEnd = 22))
        assertEquals("16 before the window ends", IntOffset(150, 252) to true, place(IntRect(338, 200, 386, 248)))
        assertEquals("16 after it starts", IntOffset(16, 252) to true, place(IntRect(20, 200, 68, 248)))
    }

    @Test
    fun aMenuOpensAboveWhereThePlayerWouldCoverItAndIsASheetWhereNeitherSideHasRoom() {
        assertEquals("ends with the page", IntOffset(126, 424) to true, place(IntRect(302, 372, 350, 420)))
        assertEquals("one more does not fit", IntOffset(126, 69) to true, place(IntRect(302, 373, 350, 421)))
        assertEquals(false, place(IntRect(302, 150, 350, 198), height = 390).second)
    }

    private fun show(pageEnd: Dp = 0.dp, dots: @Composable () -> Unit) {
        compose.setContent {
            SoulbeetTheme {
                CompositionLocalProvider(LocalPageEnd provides pageEnd) {
                    Box(Modifier.fillMaxSize().padding(16.dp), Alignment.TopEnd) { dots() }
                }
            }
        }
    }

    private fun entry(text: String) = compose.onNode(hasClickAction() and hasText(text))

    @Test
    fun anEntryClosesTheMenuBeforeItActsAndOneThatIsOffStays() {
        show {
            DotsMenu(label = "Album actions", title = "Night Garden", circle = true) {
                MenuEntry(Icons.Outlined.Edit, "Edit", { done += "edit" })
                MenuEntry(Icons.Outlined.Edit, "Share", { done += "share" }, enabled = false)
            }
        }
        compose.onNodeWithText("Edit").assertDoesNotExist()
        compose.onNodeWithContentDescription("Album actions").performClick()
        entry("Share").assertIsNotEnabled().assertHeightIsEqualTo(48.dp)
        entry("Edit").assertIsEnabled().assertHeightIsEqualTo(48.dp).performClick()
        compose.onNodeWithText("Edit").assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("edit"), done) }
    }

    @Test
    fun dotsThatAreBusyStayInPlaceAndOpenNothing() {
        val busy = mutableStateOf(false)
        show {
            DotsMenu(label = "Mix actions", title = "Rainy Day", circle = true, busy = busy.value) {
                MenuEntry(Icons.Outlined.Edit, "Refresh Mix", {})
            }
        }
        val dots = compose.onNodeWithContentDescription("Mix actions")
        val before = dots.getUnclippedBoundsInRoot()
        busy.value = true
        dots.assertIsEnabled().performClick()
        compose.onNodeWithText("Refresh Mix").assertDoesNotExist()
        assertEquals(before, dots.getUnclippedBoundsInRoot())
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w844dp-h390dp-land-mdpi")
    fun aMenuWithoutRoomIsASheetThatNamesTheAlbum() {
        show(pageEnd = 120.dp) {
            DotsMenu(label = "Album actions", title = "Night Garden", subtitle = "Hollow Pines", circle = true) {
                repeat(5) { nth -> MenuEntry(Icons.Outlined.Edit, "Entry $nth", { done += "$nth" }) }
            }
        }
        compose.onNodeWithContentDescription("Album actions").performClick()
        compose.onNodeWithText("Night Garden").assertExists()
        compose.onNodeWithText("Hollow Pines").assertExists()
        compose.onNodeWithContentDescription("Close").performClick()
        compose.onNodeWithText("Night Garden").assertDoesNotExist()
        compose.onNodeWithContentDescription("Album actions").performClick()
        entry("Entry 0").performClick()
        compose.onNodeWithText("Night Garden").assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("0"), done) }
    }
}
