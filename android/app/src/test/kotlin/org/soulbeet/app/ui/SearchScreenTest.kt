package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.unit.Dp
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
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.theme.BeetCanvas
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.CatalogActions
import org.soulbeet.app.ui.screens.SearchScreen
import java.io.File

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp")
class SearchScreenTest {
    @get:Rule val compose = createComposeRule()

    private val inset = mutableStateOf(56.dp)
    private val query = mutableStateOf("")
    private var mixes = emptyList<ContextualMixUi>()
    private val opened = mutableListOf<String>()
    private var offlineOnly = false
    private lateinit var view: View
    private val list
        get() = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange))

    private fun showSearch(height: Dp = 320.dp) {
        compose.setContent {
            SoulbeetTheme {
                view = LocalView.current
                SearchScreen(
                    state = AppUiState(
                        searchQuery = query.value,
                        contextualMixes = mixes,
                        config = PersistedAppConfig(offlineOnly = offlineOnly),
                    ),
                    artAuthority = "test",
                    bottomContentPadding = PaddingValues(bottom = inset.value),
                    onQueryChange = { query.value = it },
                    onSubmitQuery = {}, onClearRecents = {}, onSelectFilter = {},
                    onPlayTrack = {}, onStarTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
                    onOpenAlbum = {}, onOpenArtist = {}, onOpenPlaylist = {},
                    onAcquireTrack = {}, onOpenRemoteAlbum = {}, onOpenRemoteArtist = {},
                    onSearchDeepCatalog = {},
                    catalogActions = CatalogActions({}, {}, {}, {}, {}, {}),
                    onOpenMix = { opened += "open ${it.slug}" },
                    onPlayMix = { opened += "play ${it.slug}" },
                    modifier = Modifier.height(height),
                )
            }
        }
    }

    @Test
    fun controlsStayPinnedWithRoomAndKeepFocusWhenTheKeyboardAppears() {
        mixes = List(6) { mix("mix-$it", "Mix $it", 24) }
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
        offlineOnly = true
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
        offlineOnly = true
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

    private fun mix(slug: String, title: String, songs: Int) = ContextualMixUi(
        slug = slug, kind = "custom", i18nKey = "", title = title, subtitle = "", countryCode = null,
        localPct = null, ownedPct = 100, offlinePriority = false, excludeFromCoreTaste = false,
        steering = CultureSteeringOption.BALANCED, activeFrom = null, activeUntil = null, expiresAt = null,
        navidromePlaylistId = null, trackCount = songs, targetTracks = 40,
    )

    @Test
    @Config(qualifiers = "en-w390dp-h844dp-xhdpi")
    fun beforeAnyWordTheListenersMixesOpenByNameAndPlayByTheirTriangle() {
        mixes = listOf(mix("rain", "Rainy Window", 32), mix("empty", "Still Empty", 0), mix("road", "Long Way Home", 41), mix("slow", "Sunday Slow", 24), mix("kitchen", "Kitchen Dancing", 38))
        showSearch(700.dp)
        compose.onNodeWithText("Your mixes").assertExists()
        compose.onNodeWithText("Still Empty").assertDoesNotExist()
        compose.onAllNodesWithTag("SearchMix").assertCountEquals(4)
        val rows = compose.onAllNodesWithTag("SearchMix").fetchSemanticsNodes().map { it.boundsInRoot }
        assertTrue("$rows", rows.all { it.height >= with(compose.density) { 64.dp.toPx() } })
        compose.onNodeWithText("Rainy Window").performClick()
        compose.onNodeWithContentDescription("Play Long Way Home").performClick()
        compose.runOnIdle { assertEquals(listOf("open rain", "play road"), opened) }
        assertEquals("a mood word is not something to search for", "", query.value)
        capture("android-search")
    }

    @Test
    fun withoutMixesNoEmptyBlockIsLeft() {
        showSearch(700.dp)
        compose.onNodeWithText("Your mixes").assertDoesNotExist()
    }

    private fun capture(name: String) {
        val folder = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        compose.waitForIdle()
        val bitmap = compose.runOnIdle {
            Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888).also { view.draw(Canvas(it).apply { drawColor(BeetCanvas.toArgb()) }) }
        }
        File(folder).mkdirs()
        File(folder, "$name.png").outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) }
        bitmap.recycle()
    }
}
