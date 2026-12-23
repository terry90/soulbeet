package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.graphics.Bitmap
import android.graphics.Canvas
import android.os.Looper
import android.view.View
import androidx.activity.ComponentActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import java.io.File
import kotlinx.coroutines.Dispatchers
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.FavoritesStatus
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.quickPlay
import org.soulbeet.app.sampleTrack
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.screens.FirstSongsActions
import org.soulbeet.app.ui.screens.HomeScreen
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SoulbeetMediaLibraryService

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi", application = Application::class)
class QuickPlayTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val store = ViewModelStore()
    private val loved = (1..4).map { sampleTrack("t$it", "Song $it", "Artist").copy(starred = true) }
    private val saved = listOf(loved[1], sampleTrack("s", "Saved Song", "Artist"))
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(loved.associateBy { it.id }) {
        override suspend fun listStarredTracks(): List<FfiTrack> = loved
    }
    private lateinit var vm: MainViewModel
    private lateinit var root: View

    @After
    fun tearDown() = store.clear()

    private fun show() {
        compose.runOnUiThread {
            val app = ApplicationProvider.getApplicationContext<Application>()
            shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
            vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            vm.ioDispatcher = Dispatchers.Main
            vm.coreClientProvider = { core }
        }
        compose.setContent {
            SoulbeetTheme {
                root = LocalView.current
                val state by vm.uiState.collectAsState()
                Box(
                    Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas),
                    contentAlignment = Alignment.BottomCenter,
                ) {
                    HomeScreen(
                        state = state, artAuthority = "org.soulbeet.app.art", bottomContentPadding = PaddingValues(0.dp),
                        onResumeItem = {}, onOpenMix = {}, onPlayMix = {}, onOpenTriage = {}, onOpenPlaylist = {},
                        onPlayTrack = {}, onQuickPlayHeart = vm::toggleQuickPlayHeart, onAddToPlaylist = {}, onShareTrack = {},
                        onTriggerSync = {},
                        firstSongs = FirstSongsActions(
                            changeLink = {}, preview = {}, findSong = {}, viewActivity = {}, openSettings = {}, retry = {},
                            goOnline = {}, openLibrary = {}, check = {}, stands = {},
                        ),
                    )
                    UndoNoticeBar(state.undoNotice, vm::undo, Modifier.undoNoticePlace(PaddingValues(0.dp)))
                }
            }
        }
        compose.waitUntil(5_000) {
            shadowOf(Looper.getMainLooper()).idle()
            !vm.uiState.value.isBooting
        }
        compose.runOnUiThread {
            vm.updateUiStateForTest {
                it.copy(
                    hasLoadedLibrarySnapshot = true,
                    starredTracks = loved,
                    favorites = FavoritesStatus(linked = true, known = true),
                    offlineTracks = saved,
                    offlineTrackIds = saved.mapTo(hashSetOf()) { song -> song.id },
                    recentTracks = quickPlay(loved, saved),
                )
            }
        }
        compose.waitForIdle()
    }

    private fun picture(name: String) {
        val folder = System.getenv("SOULBEET_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val picture = Bitmap.createBitmap(root.width, root.height, Bitmap.Config.ARGB_8888)
        root.draw(Canvas(picture))
        File(folder).mkdirs()
        File(folder, "$name.png").outputStream().use { picture.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun hearts() = compose.onAllNodesWithContentDescription("Favorited")
    private fun songs() = vm.uiState.value.recentTracks.map { it.id }

    /** Two taps in the time of one finger. The notice would let more time pass in between. */
    private fun tapTwice(row: Int) {
        compose.mainClock.autoAdvance = false
        repeat(2) {
            hearts()[row].performClick()
            compose.mainClock.advanceTimeBy(100)
        }
        compose.mainClock.autoAdvance = true
    }

    private fun rest() {
        compose.mainClock.advanceTimeBy(600)
        compose.waitForIdle()
    }

    @Test
    fun aHeartTakenOffOnHomeSparesTheNextSongAndCanBeUndone() {
        show()
        assertEquals(listOf("t1", "t2", "t3", "t4", "s"), songs())
        picture("android-home-quick-play")
        val place = hearts()[0].getUnclippedBoundsInRoot()
        hearts()[0].performClick()
        rest()
        assertEquals("the next song took the place", place, hearts()[0].getUnclippedBoundsInRoot())
        compose.onNodeWithText("Undo").assertIsDisplayed()
        picture("android-home-quick-play-heart-off")
        compose.onNodeWithText("Undo").performClick()
        assertEquals(listOf("t1", "t2", "t3", "t4", "s"), songs())
        rest()

        tapTwice(2)
        assertEquals("the second tap of a double tap", listOf("t1", "t2", "t4", "s"), songs())
        rest()
        hearts()[2].performClick()
        assertEquals(listOf("t1", "t2", "s"), songs())
    }

    @Test
    fun aSavedSongGoesToTheOtherSavedOnesAndTheNextOneIsSpared() {
        show()
        tapTwice(1)
        assertEquals(listOf("t1", "t3", "t4", "t2", "s"), songs())
        compose.onNodeWithText("Undo").assertDoesNotExist()
        compose.onNodeWithText("Song 2").assertIsDisplayed()
    }
}
