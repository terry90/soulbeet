package org.soulbeet.app.ui

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.SearchScreen

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp")
class SearchScreenTest {
    @get:Rule val compose = createComposeRule()

    private val inset = mutableStateOf(56.dp)
    private val query = mutableStateOf("")
    private val list
        get() = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange))

    private fun showSearch() {
        compose.setContent {
            SoulbeetTheme {
                SearchScreen(
                    state = AppUiState(searchQuery = query.value),
                    artAuthority = "test",
                    bottomContentPadding = PaddingValues(bottom = inset.value),
                    onQueryChange = { query.value = it },
                    onSubmitQuery = {}, onClearRecents = {}, onSelectFilter = {},
                    onPlayTrack = {}, onStarTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
                    onOpenAlbum = {}, onOpenArtist = {}, onOpenPlaylist = {},
                    onAcquireTrack = {}, onOpenRemoteAlbum = {}, onOpenRemoteArtist = {},
                    onSearchDeepCatalog = {},
                    modifier = Modifier.height(320.dp),
                )
            }
        }
    }

    @Test
    fun controlsStayPinnedWithRoomAndKeepFocusWhenTheKeyboardAppears() {
        showSearch()
        val field = compose.onNode(hasSetTextAction())
        val initial = field.fetchSemanticsNode().boundsInRoot.top
        list.performScrollToIndex(1)
        assertEquals(initial, field.fetchSemanticsNode().boundsInRoot.top, 1f)
        field.performClick().assertIsFocused()
        compose.runOnIdle { inset.value = 224.dp }
        field.assertIsFocused().performTextInput("Moon")
        compose.runOnIdle { assertEquals("Moon", query.value) }
        assertEquals(initial, field.fetchSemanticsNode().boundsInRoot.top, 1f)
    }

    @Test
    @Config(qualifiers = "en-w800dp-h320dp-land")
    fun wideShortWindowsKeepFiltersBesideTheQuery() {
        inset.value = 196.dp
        query.value = "Moon"
        showSearch()
        val field = compose.onNode(hasSetTextAction()).fetchSemanticsNode().boundsInRoot
        val filter = compose.onNodeWithText("Tracks").fetchSemanticsNode().boundsInRoot
        val result = compose.onNodeWithText("No matches", substring = true).fetchSemanticsNode().boundsInRoot
        val panelTop = list.fetchSemanticsNode().boundsInRoot.bottom - with(compose.density) { inset.value.toPx() }
        assertTrue("field=$field filter=$filter", filter.left > field.right && filter.center.y in field.top..field.bottom)
        assertTrue("result=$result panelTop=$panelTop", result.top > filter.bottom && result.top < panelTop)
    }

    @Test
    fun filtersAndLastResultScrollAboveThePlayerInShortWindows() {
        inset.value = 224.dp
        query.value = "Moon"
        showSearch()
        val panelTop = list.fetchSemanticsNode().boundsInRoot.bottom - with(compose.density) { inset.value.toPx() }
        list.performSemanticsAction(SemanticsActions.ScrollBy) { scroll ->
            scroll(0f, with(compose.density) { 60.dp.toPx() })
        }
        val filter = compose.onNodeWithText("Tracks").fetchSemanticsNode().boundsInRoot
        assertTrue("filter=$filter panelTop=$panelTop", filter.top >= 0f && filter.bottom <= panelTop)
        list.performScrollToIndex(1)
        val result = compose.onNodeWithText("No matches", substring = true).fetchSemanticsNode().boundsInRoot
        assertTrue("result=$result panelTop=$panelTop", result.top >= 0f && result.bottom <= panelTop)
    }
}
