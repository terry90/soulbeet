package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.annotation.StringRes
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isToggleable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppTab
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.R
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.playInPlayer
import org.soulbeet.app.sharedSong
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** One star in the whole app, from the press to what would be sent. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class OneStarAppTest {
    @get:Rule val compose = createEmptyComposeRule()

    private val dispatcher = StandardTestDispatcher()
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()).apply {
        oneStarKnown = true
        oneStarServer = { true }
    }
    private lateinit var vm: MainViewModel

    private fun text(@StringRes id: Int, vararg args: Any) = RuntimeEnvironment.getApplication().getString(id, *args)
    private val sent get() = core.enqueuedMutations.map { (it as FfiOutboxMutation.Rate).songId to it.rating.toInt() }
    private val stars get() = vm.uiState.value.effectivePlayback.userRating

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app.packageManager).addActivityIfNotPresent(ComponentName(app, TurningActivity::class.java))
        shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
        Dispatchers.setMain(dispatcher)
        vm = MainViewModel(app)
        vm.coreClientProvider = { core }
        vm.ioDispatcher = dispatcher
        // What is stored on the phone is read first.
        repeat(20) {
            dispatcher.scheduler.runCurrent()
            Thread.sleep(5)
        }
        vm.updateUiStateForTest {
            it.copy(
                isBooting = false,
                config = it.config.copy(
                    serverUrl = "https://soulbeet.example",
                    authKind = StoredAuthKind.BEARER,
                    authToken = "token",
                    offlineOnly = false,
                ),
            )
        }
        playInPlayer("lantern", "Moth Lantern", rating = 3, artist = "Hollow Pines", album = "Night Garden")
    }

    @After
    fun tearDown() {
        SoulbeetMediaRepository.shared.reset()
        Dispatchers.resetMain()
    }

    private fun pass(ms: Long) {
        ShadowSystemClock.advanceBy(Duration.ofMillis(ms))
        dispatcher.scheduler.advanceTimeBy(ms)
        // A rating is stored outside the screen, on a thread of its own.
        repeat(20) {
            dispatcher.scheduler.runCurrent()
            Thread.sleep(5)
        }
        compose.mainClock.advanceTimeBy(700)
        compose.waitForIdle()
    }

    private fun inTheApp(check: (ActivityScenario<TurningActivity>) -> Unit) {
        TurningActivity.shown = { SoulbeetApp(vm) }
        ActivityScenario.launch(TurningActivity::class.java).use {
            // A song that plays moves its bar for as long as it is shown.
            compose.mainClock.autoAdvance = false
            pass(100)
            check(it)
        }
    }

    private fun nodes(matcher: SemanticsMatcher): List<SemanticsNode> =
        compose.onAllNodes(matcher).fetchSemanticsNodes(atLeastOneRootRequired = false)

    /** What can be pressed in the window that shows [other]. */
    private fun beside(other: SemanticsMatcher, matcher: SemanticsMatcher): List<SemanticsNode> {
        val window = nodes(other).single().root
        return nodes(matcher).filter { it.root === window }
    }

    private val undo get() = hasText(text(R.string.modal_undo))
    private val switch get() = isToggleable() and hasText(text(R.string.settings_sharing_auto_delete_title))

    @Test
    fun undoStaysInReachInTheSettings() = inTheApp {
        vm.rateTrack("lantern", 1)
        pass(300)
        compose.saveScreen("notice-app")
        assertEquals(1, stars)
        compose.onNodeWithText(text(R.string.undo_one_star_link)).performClick()
        pass(1_000)
        compose.focusSheet()
        pass(10)
        compose.saveScreen("settings-notice")

        val undoInSettings = beside(switch, undo).single()
        assertTrue("The setting itself is not a link", beside(switch, hasText(text(R.string.undo_one_star_link))).isEmpty())
        compose.onNode(SemanticsMatcher("Undo in the settings") { it.id == undoInSettings.id && it.root === undoInSettings.root })
            .performClick()
        pass(20_000)
        assertEquals(3, stars)
        assertNull(vm.uiState.value.undoNotice)
        assertTrue("Settings stay open", vm.uiState.value.showSettingsSheet)
        assertTrue(sent.isEmpty() && core.oneStarWrites.isEmpty())
    }

    @Test
    fun theTimeRunsOnInTheSettings() = inTheApp {
        vm.rateTrack("lantern", 1)
        pass(300)
        compose.onNodeWithText(text(R.string.undo_one_star_link)).performClick()
        pass(5_000)
        assertEquals(listOf("lantern" to 1), sent)
        assertTrue(beside(switch, undo).isEmpty())
    }

    @Test
    fun aTurnedPhoneNeitherSendsNorForgetsTheStarThatWaits() {
        for (wait in listOf(false, true)) inTheApp { app ->
            vm.setShowNowPlayingSheet(true)
            pass(1_000)
            vm.rateTrack("lantern", 1)
            pass(500)
            for (side in listOf("+w844dp-h390dp-land", "+w390dp-h844dp-port")) {
                RuntimeEnvironment.setQualifiers(side)
                app.recreate()
                pass(500)
                assertEquals(side, 1, nodes(undo).size)
                assertEquals(1, stars)
                assertTrue(sent.isEmpty())
            }
            if (wait) pass(5_000) else compose.onNode(undo).performClick()
            pass(20_000)
            assertEquals(if (wait) listOf("lantern" to 1) else emptyList(), sent)
            assertEquals(if (wait) 1 else 3, stars)
        }
    }

    @Test
    @Config(qualifiers = "en-w844dp-h390dp-land-xhdpi")
    fun onTheSideTheNoticeLiesOnTheCoverOnly() = inTheApp {
        vm.setShowNowPlayingSheet(true)
        pass(1_000)
        vm.rateTrack("lantern", 1)
        pass(300)
        compose.saveScreen("notice-now-playing-side")
        val sentence = nodes(hasContentDescription(text(R.string.undo_one_star, "Moth Lantern"))).single().boundsInRoot
        val button = beside(undo, undo).single().boundsInRoot
        val header = nodes(hasContentDescription(text(R.string.android_player_collapse_cd))).single().boundsInRoot
        val transport = nodes(hasContentDescription(text(R.string.android_player_shuffle_cd))).single().boundsInRoot
        assertTrue("$sentence is under $header", sentence.top >= header.bottom)
        assertTrue("$button is left of $transport", button.right < transport.left)
    }

    @Test
    fun theNoticeInThePlayer() = inTheApp {
        vm.setShowNowPlayingSheet(true)
        pass(1_000)
        vm.rateTrack("lantern", 1)
        pass(300)
        compose.saveScreen("notice-now-playing")
        assertEquals(1, nodes(undo).size)
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theNoticeInThePlayerOnTheSmallestPhone() = inTheApp {
        vm.setShowNowPlayingSheet(true)
        pass(1_000)
        vm.rateTrack("lantern", 1)
        pass(300)
        compose.saveScreen("notice-now-playing-ru-320")
        val link = compose.onNodeWithText(text(R.string.undo_one_star_link), useUnmergedTree = true)
        assertEquals(2, link.layout().lineCount)
        compose.assertSameRoomBelowAsBeside(link)
        assertEquals(1, nodes(undo).size)
    }

    private fun newSong(id: String) = TriageCardItem(
        discovery = FfiDiscoveryTrack(
            id = "pick-$id", songId = "song-$id", artist = "Static Harbor", title = "Song $id", album = null,
            folderPath = null, profileSlug = "fresh_picks", mixSlug = null, status = "pending", createdAt = null,
            expiresAt = null, reasonJson = null, excludeFromCoreTaste = false, updatedAt = 1_700_000_000L,
        ),
        track = null,
        isOfflineCached = false,
    )

    /** Where the last window over the app stands, without the room around its words. */
    private fun said(room: Int): Rect = WindowInspector.getGlobalWindowViews().last().let { popup ->
        val at = popup.layoutParams as WindowManager.LayoutParams
        val margin = room * popup.resources.displayMetrics.density
        Rect(at.x.toFloat(), at.y + margin, at.x + popup.width.toFloat(), at.y + popup.height - margin)
    }

    private fun assertBelowUndo(words: String, room: Int, name: String) {
        pass(300)
        compose.saveScreen(name)
        compose.onNode(hasText(words, substring = true)).assertIsDisplayed()
        val stands = nodes(undo).single().boundsInWindow
        assertEquals("8 below Undo", stands.bottom + 8 * density, said(room).top, 2f)
    }

    private val density get() = RuntimeEnvironment.getApplication().resources.displayMetrics.density

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingThatIsSaidOnDiscoverCoversUndo() = inTheApp {
        vm.updateUiStateForTest {
            it.copy(selectedTab = AppTab.DISCOVER, hasLoadedLibrarySnapshot = true, triageDeck = listOf(newSong("a"), newSong("b")))
        }
        pass(300)
        vm.rateTrack("lantern", 1)
        pass(300)
        val stands = nodes(undo).single().boundsInWindow
        val refusal = "Song b was not kept"
        vm.updateUiStateForTest { it.copy(notice = UiNotice(refusal, isError = true)) }
        assertBelowUndo(refusal, 10, "undo-high-refused")
        vm.shareInbox.arrived(sharedSong("7", "Cold Frame"), showCard = true)
        pass(100)
        assertTrue("What was refused is said first", nodes(hasText(text(R.string.notifications_view))).isEmpty())
        vm.dismissNotice()
        assertBelowUndo("Cold Frame", 8, "undo-high-shared")
        assertEquals("Undo does not move", stands, nodes(undo).single().boundsInWindow)
    }
}
