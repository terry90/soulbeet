package org.soulbeet.app.ui.components

import android.accessibilityservice.AccessibilityServiceInfo
import android.content.Context
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.InputMode
import androidx.compose.ui.platform.LocalInputModeManager
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.requestFocus
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.R
import org.soulbeet.app.ShareHistoryUiState
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.focusSheet
import org.soulbeet.app.ui.screens.ShareHistorySheet
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.media.R as MediaR

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
class ListMessageTest {
    @get:Rule val compose = createComposeRule()

    private val resources get() = ApplicationProvider.getApplicationContext<Context>().resources
    private var retries = 0
    private var goneOnline = 0

    private fun string(id: Int): String = resources.getString(id)

    /** What is seen of [text]: the room for the failure lies unread under it. */
    private fun place(text: String): Rect =
        compose.onAllNodesWithText(text, useUnmergedTree = true).onLast().fetchSemanticsNode().boundsInRoot

    private fun retry() = compose.onNode(hasText(string(R.string.android_common_retry)) and hasClickAction())

    private fun open(state: State<ShareHistoryUiState>) {
        compose.setContent {
            SoulbeetTheme {
                ShareHistorySheet(
                    historyState = state.value, currentUsername = "alice", notice = null, onDismissNotice = {},
                    onDismiss = {}, onSelectDirection = {}, onRefresh = { retries += 1 },
                    onGoOnline = { goneOnline += 1 },
                )
            }
        }
        compose.focusSheet()
    }

    @Test
    fun `every part of the shares list has its place`() {
        val state = mutableStateOf(ShareHistoryUiState(isOpen = true, isLoading = true))
        open(state)
        val loading = place(string(R.string.android_share_loading_history))
        assertEquals("one line of 20", 40f, loading.height, 0f)

        compose.runOnIdle { state.value = state.value.copy(isLoading = false, error = "Timed out") }
        val failed = place(string(R.string.activity_err_load_shares))
        assertEquals(loading.top, failed.top, 0f)
        compose.onNodeWithText(string(R.string.activity_err_load_shares))
            .assert(hasText("Timed out"))
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite))
        val button = retry().fetchSemanticsNode().boundsInRoot
        assertEquals("48 dp", 96f, button.height, 0f)
        assertEquals("4 dp under the title", failed.bottom + 8f, place("Timed out").top, 0f)
        assertEquals("20 dp over the button", place("Timed out").bottom + 40f, button.top, 0f)
        assertEquals("20 dp beside its word", button.left + 40f, place(string(R.string.android_common_retry)).left, 0f)
    }

    @OptIn(ExperimentalComposeUiApi::class)
    @Test
    fun `retry waits without losing the keyboard`() {
        val busy = mutableStateOf(false)
        compose.setContent {
            val input = LocalInputModeManager.current
            LaunchedEffect(Unit) { input.requestInputMode(InputMode.Keyboard) }
            SoulbeetTheme {
                ListMessage(
                    Icons.Outlined.WarningAmber, "Could not load", action = string(R.string.android_common_retry),
                    onAction = { retries += 1 }, busy = busy.value, failed = true,
                )
            }
        }
        retry().requestFocus().assertIsFocused().performClick()
        assertEquals(1, retries)
        val button = retry().fetchSemanticsNode().boundsInRoot
        compose.runOnIdle { busy.value = true }
        retry().assertIsNotEnabled().assertIsFocused().performClick()
        assertEquals("a second tap asks nothing", 1, retries)
        assertEquals(button, retry().fetchSemanticsNode().boundsInRoot)
    }

    private fun theSheetKeepsItsHeight() {
        val state = mutableStateOf(ShareHistoryUiState(isOpen = true, isLoading = true))
        open(state)
        val heading = { place(string(R.string.android_settings_share_history)) }
        val loading = heading()
        val reasons = listOf("Timed out", "The server answered with something else. ".repeat(5))
        for (reason in reasons) for (again in listOf(false, true)) {
            compose.runOnIdle { state.value = state.value.copy(isLoading = again, error = reason) }
            assertEquals("$reason $again", loading, heading())
            retry().assertExists()
        }
        for (direction in FfiShareDirection.entries) {
            compose.runOnIdle { state.value = ShareHistoryUiState(isOpen = true, direction = direction) }
            assertEquals("$direction", loading, heading())
            retry().assertDoesNotExist()
        }
        compose.runOnIdle { state.value = ShareHistoryUiState(isOpen = true, offline = true) }
        assertEquals("offline", loading, heading())
    }

    @Test
    fun `the sheet keeps its height in English`() = theSheetKeepsItsHeight()

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun `the sheet keeps its height in Russian`() = theSheetKeepsItsHeight()

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun `the sheet keeps its height in Russian on a narrow phone`() = theSheetKeepsItsHeight()

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun `the sheet keeps its height in German on a narrow phone`() = theSheetKeepsItsHeight()

    @Test
    fun `the sheet keeps its height with large text`() {
        RuntimeEnvironment.setFontScale(2f)
        theSheetKeepsItsHeight()
    }

    /** Taller than the screen, so that the sheet would keep its height by itself. */
    @Test
    @Config(qualifiers = "ru-w320dp-h2400dp-xhdpi")
    fun `the sheet keeps its height with large text in Russian on a narrow phone`() {
        RuntimeEnvironment.setFontScale(2f)
        theSheetKeepsItsHeight()
    }

    @Test
    fun `the same failure again is a change for TalkBack`() {
        val manager = shadowOf(
            ApplicationProvider.getApplicationContext<Context>().getSystemService(AccessibilityManager::class.java),
        )
        manager.setEnabledAccessibilityServiceList(listOf(AccessibilityServiceInfo()))
        manager.setEnabled(true)
        val busy = mutableStateOf(false)
        compose.setContent {
            SoulbeetTheme {
                ListMessage(
                    Icons.Outlined.WarningAmber, "Could not load", line = "Timed out",
                    action = "Retry", busy = busy.value, failed = true, roomFor = "Could not load",
                )
            }
        }
        val region = { compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)).fetchSemanticsNode().id }
        /** How often the region told of a change. They are collected for a moment first. */
        val changes = {
            compose.mainClock.advanceTimeBy(1_000)
            compose.waitForIdle()
            manager.sentAccessibilityEvents.count {
                it.eventType == AccessibilityEvent.TYPE_WINDOW_CONTENT_CHANGED && shadowOf(it).virtualDescendantId == region()
            }
        }
        val id = region()
        compose.runOnIdle { busy.value = true }
        val before = changes()
        compose.runOnIdle { busy.value = false }
        val after = changes()
        assertEquals("the region stays", id, region())
        assertTrue("$before, then $after", after > before)
    }

    @Test
    fun `offline only is no failure and can be ended here`() {
        val state = mutableStateOf(ShareHistoryUiState(isOpen = true, error = "Timed out", offline = true))
        open(state)
        compose.onNodeWithText(string(R.string.android_common_offline_only_mode))
            .assert(hasText(string(R.string.activity_shares_offline_hint)))
        for (text in listOf("Timed out", string(R.string.activity_err_load_shares))) {
            compose.onNodeWithText(text).assertDoesNotExist()
        }
        retry().assertDoesNotExist()
        compose.onNode(hasText(string(MediaR.string.player_go_online)) and hasClickAction()).performClick()
        assertEquals(listOf(1, 0), listOf(goneOnline, retries))
        compose.onNodeWithContentDescription(string(R.string.android_share_refresh_history_cd)).assertDoesNotExist()
    }
}
