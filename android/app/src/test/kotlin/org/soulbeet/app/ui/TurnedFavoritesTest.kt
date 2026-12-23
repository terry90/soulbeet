package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.os.Looper
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.FavoritesStatus
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.sampleTrack
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SoulbeetMediaLibraryService

/** The app is started anew when the phone is turned. What the listener was doing goes on. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-port-xhdpi", application = Application::class)
class TurnedFavoritesTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val store = ViewModelStore()
    private val songs = (1..20).map { sampleTrack("t$it", "Song $it", "Artist").copy(starred = true) }
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(songs.associateBy { it.id }) {
        override suspend fun listStarredTracks(): List<FfiTrack> = songs
    }
    private lateinit var vm: MainViewModel

    @After
    fun tearDown() = store.clear()

    @Composable
    private fun Page() = SoulbeetTheme {
        val state by vm.uiState.collectAsState()
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.BottomCenter) {
            LibraryScreen(
                state = state,
                artAuthority = "org.soulbeet.app.art",
                bottomContentPadding = PaddingValues(0.dp),
                onToggleOfflineOnly = {}, onSelectCategory = vm::setLibraryCategory, onOpenPlaylist = {}, onOpenAlbum = {},
                onOpenArtist = {}, onTogglePin = { _, _ -> }, onPlayQueue = { _, _, _ -> }, onPlayTriageCard = {},
                onTakeOffFavorites = vm::takeOffFavorites, onRemoveTrack = {}, onAddToPlaylist = {},
                onShareTrack = {}, onCreatePlaylist = { _, _ -> },
                onLibraryTrackQueryChange = {}, onSelectLibraryTrackSort = {}, onToggleLibraryTrackSortOrder = {},
                onLoadMoreLibraryTracks = {}, onRetryLibraryTracks = {}, onPlayAllLibraryTracks = {},
                onPlayShuffledLibraryTracks = {},
            )
            UndoNoticeBar(state.undoNotice, vm::undo, Modifier.undoNoticePlace(PaddingValues(0.dp)))
        }
    }

    private fun show() {
        compose.runOnUiThread {
            if (!::vm.isInitialized) {
                val app = ApplicationProvider.getApplicationContext<Application>()
                shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
                vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
                vm.ioDispatcher = Dispatchers.Main
                vm.coreClientProvider = { core }
            }
            compose.activity.setContent { Page() }
        }
        compose.waitUntil(5_000) {
            shadowOf(Looper.getMainLooper()).idle()
            !vm.uiState.value.isBooting
        }
    }

    private fun turn(way: String) {
        RuntimeEnvironment.setQualifiers("+$way")
        compose.activityRule.scenario.recreate()
        show()
    }

    private val list get() = compose.onNode(hasScrollToNodeAction())
    private fun sections() = compose.onNode(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.DropdownList))

    private fun turningKeepsTheUndoAndTheOpenSections() {
        show()
        compose.runOnUiThread {
            vm.updateUiStateForTest {
                it.copy(
                    hasLoadedLibrarySnapshot = true,
                    libraryCategory = LibraryCategory.STARRED,
                    starredTracks = songs,
                    favorites = FavoritesStatus(linked = true, known = true),
                )
            }
        }
        val heart = hasContentDescription("Favorited")
        list.performScrollToNode(hasText("Song 2"))
        compose.onAllNodes(heart)[1].performClick()
        assertEquals(songs - songs[1], vm.uiState.value.starredTracks)

        for (way in listOf("w844dp-h390dp-land", "w390dp-h844dp-port")) {
            turn(way)
            compose.onNodeWithText("Undo").assertIsDisplayed()
            list.performScrollToNode(hasText("Song 20"))
            compose.onNodeWithText("Song 20").assertIsDisplayed()
        }

        list.performScrollToNode(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.DropdownList))
        sections().performClick()
        for (way in listOf("w844dp-h390dp-land", "w390dp-h844dp-port")) {
            turn(way)
            compose.onNode(isPopup()).assertExists()
            compose.onNode(isSelected() and hasAnyAncestor(isPopup())).assertIsDisplayed()
        }
        compose.onNode(isSelected() and hasAnyAncestor(isPopup())).performClick()
        compose.onNode(isPopup()).assertDoesNotExist()

        compose.onNodeWithText("Undo").performClick()
        assertEquals(songs, vm.uiState.value.starredTracks)
    }

    @Test
    fun turningThePhoneKeepsTheUndoAndTheOpenSections() = turningKeepsTheUndoAndTheOpenSections()

    @Test
    fun turningThePhoneKeepsThemWithTwiceTheTextSize() {
        RuntimeEnvironment.setFontScale(2f)
        turningKeepsTheUndoAndTheOpenSections()
    }
}
