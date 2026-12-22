package org.soulbeet.app.ui.components

import android.content.Context
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.R
import org.soulbeet.app.ShareHistoryUiState
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.focusSheet
import org.soulbeet.app.ui.screens.ShareHistorySheet

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
class ListMessageTest {
    @get:Rule val compose = createComposeRule()

    private fun title(text: String): Rect =
        compose.onNodeWithText(text, useUnmergedTree = true).fetchSemanticsNode().boundsInRoot

    private fun theSharesListKeepsItsPlace() {
        val resources = ApplicationProvider.getApplicationContext<Context>().resources
        val state = mutableStateOf(ShareHistoryUiState(isOpen = true, isLoading = true))
        var retries = 0
        compose.setContent {
            SoulbeetTheme {
                ShareHistorySheet(
                    historyState = state.value, currentUsername = "alice", notice = null, onDismissNotice = {},
                    onDismiss = {}, onSelectDirection = {}, onRefresh = { retries += 1 },
                )
            }
        }
        compose.focusSheet()
        val heading = title(resources.getString(R.string.android_settings_share_history))
        val loading = title(resources.getString(R.string.android_share_loading_history))
        assertEquals("one line of 20", 40f, loading.height, 0f)

        compose.runOnIdle { state.value = state.value.copy(isLoading = false, error = "Timed out") }
        val failed = resources.getString(R.string.activity_err_load_shares)
        assertEquals(loading.top, title(failed).top, 0f)
        compose.onNodeWithText(failed)
            .assert(hasText("Timed out"))
            .assert(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite))
        val retry = compose.onNode(hasText(resources.getString(R.string.android_common_retry)) and hasClickAction())
        val place = retry.assertIsEnabled().fetchSemanticsNode().boundsInRoot
        assertEquals("48 dp", 96f, place.height, 0f)
        assertEquals("4 dp under the title", title(failed).bottom + 8f, title("Timed out").top, 0f)
        assertEquals("20 dp over the button", title("Timed out").bottom + 40f, place.top, 0f)
        retry.performClick()
        assertEquals(1, retries)

        compose.runOnIdle { state.value = state.value.copy(isLoading = true) }
        assertEquals(loading.top, title(failed).top, 0f)
        assertEquals(place, retry.assertIsNotEnabled().fetchSemanticsNode().boundsInRoot)

        compose.runOnIdle { state.value = state.value.copy(isLoading = false, error = null) }
        assertEquals(loading.top, title(resources.getString(R.string.android_share_empty_all)).top, 0f)
        assertEquals("the sheet keeps its height", heading, title(resources.getString(R.string.android_settings_share_history)))
        retry.assertDoesNotExist()
    }

    @Test
    fun `the shares list keeps its place in English`() = theSharesListKeepsItsPlace()

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun `the shares list keeps its place in Russian`() = theSharesListKeepsItsPlace()
}
