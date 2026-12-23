package org.soulbeet.app.ui

import androidx.annotation.StringRes
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.test.ExperimentalTestApi
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performKeyInput
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.semantics.SemanticsActions
import androidx.test.platform.app.InstrumentationRegistry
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
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.SettingNotSaved
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.core.FfiCacheStats

/** One press turns deletion on only when it was meant for the switch. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class DeletionPressTest {
    @get:Rule val compose = createComposeRule()

    private val asked = mutableListOf<String>()
    private var state by mutableStateOf(AppUiState(acceptShares = true, oneStar = OneStarUi(enabled = false)))

    private fun text(@StringRes id: Int) = RuntimeEnvironment.getApplication().getString(id)
    private val switch get() = compose.onNode(isToggleable() and hasText(text(R.string.settings_sharing_auto_delete_title)))
    private val retry get() = compose.onNodeWithText(text(R.string.android_common_retry))
    private fun box(of: androidx.compose.ui.test.SemanticsNodeInteraction): Rect = of.fetchSemanticsNode().boundsInRoot

    private fun show() {
        compose.setContent { SettingsOf(state, asked, onDismissNotice = { state = state.copy(notice = null) }) }
        compose.focusSheet()
        compose.mainClock.autoAdvance = false
    }

    private fun tap(at: Offset) {
        compose.onAllNodes(isRoot()).onLast().performTouchInput {
            down(at)
            advanceEventTime(40)
            up()
        }
        compose.mainClock.advanceTimeBy(150)
    }

    private fun becomes(next: AppUiState, after: Long = 100) {
        compose.runOnIdle { state = next }
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(after)
    }

    /** What the view model does: the change is saved within a moment. */
    private fun save() = becomes(state.copy(oneStar = OneStarUi(enabled = asked.last().endsWith("true"))))

    private fun openLibrary() {
        tap(box(compose.onNode(hasText(text(R.string.settings_tab_library)) and hasClickAction())).center)
        compose.mainClock.advanceTimeBy(700)
        switch.performScrollTo()
        compose.mainClock.advanceTimeBy(700)
    }

    private fun aDoubleTapOnMyLibrary() {
        show()
        val home = box(compose.onNode(hasText(text(R.string.settings_tab_library)) and hasClickAction()))
        // Where the switch lies on the next page, found on a second look.
        tap(home.center)
        val red = box(switch)
        val both = home.intersect(red)
        assertTrue("The switch lies where My Library was: $home $red", both.height > 0)
        val back = RuntimeEnvironment.getApplication()
            .getString(R.string.android_search_back_to_name, text(R.string.android_settings_title))
        tap(box(compose.onNodeWithContentDescription(back)).center)
        compose.mainClock.advanceTimeBy(700)
        asked.clear()

        val at = Offset(home.center.x, both.center.y)
        tap(at)
        assertTrue("My Library is open", box(switch).contains(at))
        tap(at)
        tap(at)
        assertEquals(emptyList<String>(), asked)
        compose.mainClock.advanceTimeBy(500)
        tap(at)
        assertEquals(listOf("delete true"), asked)
    }

    @Test
    @Config(qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun aDoubleTapOnMyLibraryChangesNothingOnTheSide() = aDoubleTapOnMyLibrary()

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aDoubleTapOnMyLibraryChangesNothingOnASmallPhone() = aDoubleTapOnMyLibrary()

    @Test
    fun aDoubleTapOnTheSwitchIsOneChange() {
        show()
        openLibrary()
        val at = box(switch).center
        tap(at)
        assertEquals(listOf("delete true"), asked)
        save()
        tap(at)
        assertEquals("The second tap does not take the first one back", listOf("delete true"), asked)
        compose.mainClock.advanceTimeBy(500)
        tap(at)
        save()
        tap(at)
        assertEquals(listOf("delete true", "delete false"), asked)
    }

    @Test
    fun aPressOnAnythingElseGoesBeforeTheSwitch() {
        show()
        openLibrary()
        val shares = compose.onNode(isToggleable() and hasText(text(R.string.android_settings_accept_shares)))
        tap(box(shares).center)
        tap(box(switch).center)
        assertEquals(listOf("accept false"), asked)

        becomes(state.copy(oneStar = OneStarUi(enabled = true)), after = 600)
        tap(box(shares).center)
        tap(box(switch).center)
        assertEquals("Off counts at once", listOf("accept false", "accept false", "delete false"), asked)
    }

    @Test
    fun aDoubleTapOnAMessageOverTheSwitchOnlyClosesTheMessage() {
        show()
        openLibrary()
        val message = "Could not reach the server."
        becomes(state.copy(notice = UiNotice(message, isError = true)), after = 700)
        compose.onNodeWithText(message).performTouchInput {
            down(center)
            advanceEventTime(40)
            up()
        }
        compose.mainClock.advanceTimeBy(150)
        assertNull(state.notice)
        val at = box(switch).center
        tap(at)
        assertEquals(emptyList<String>(), asked)
        compose.mainClock.advanceTimeBy(500)
        tap(at)
        assertEquals(listOf("delete true"), asked)
    }

    @Test
    fun retryOfARefusedChangeFollowsTheSameRule() {
        show()
        openLibrary()
        becomes(state.copy(oneStar = OneStarUi(enabled = false, refused = OneStarUi.Refusal(true, SettingNotSaved.NoAnswer))))
        val at = box(retry).center
        tap(at)
        assertEquals("It has only just come", emptyList<String>(), asked)
        compose.mainClock.advanceTimeBy(500)
        tap(at)
        tap(at)
        assertEquals(listOf("delete true"), asked)
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aSwitchThatWasMovedHasToStandStill() {
        show()
        openLibrary()
        val place = box(switch)
        // A warning comes in above it.
        becomes(state.copy(cacheStats = FfiCacheStats(8192uL, 8192uL, 0uL, 1uL, 1uL, 0uL, 0uL, 4096uL)))
        assertTrue(box(switch).top > place.top)
        compose.mainClock.advanceTimeBy(300)
        tap(box(switch).center)
        assertEquals(emptyList<String>(), asked)
        compose.mainClock.advanceTimeBy(500)
        tap(box(switch).center)
        assertEquals(listOf("delete true"), asked)
    }

    @Test
    @OptIn(ExperimentalTestApi::class)
    fun aHeldKeyAndAScreenReaderPressOnce() {
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state = state.copy(settingsAtOneStar = true)
        show()
        compose.mainClock.advanceTimeBy(700)
        switch.performKeyInput {
            keyDown(Key.Enter)
            advanceEventTime(2_000)
            keyUp(Key.Enter)
        }
        assertEquals(listOf("delete true"), asked)
        switch.performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(listOf("delete true"), asked)
        compose.mainClock.advanceTimeBy(600)
        switch.performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(listOf("delete true", "delete true"), asked)
        switch.performSemanticsAction(SemanticsActions.OnClick)
        assertEquals(listOf("delete true", "delete true"), asked)
    }
}
