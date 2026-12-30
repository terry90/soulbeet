package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppTab
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.catalogRows
import org.soulbeet.app.catalogSong
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.CatalogSearchListener
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** Music and Sources in the whole app, from the press to what is asked. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class SourcesAppTest {
    @get:Rule val compose = createEmptyComposeRule()

    private val dispatcher = StandardTestDispatcher()
    private val stub = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private val asked = mutableListOf<String>()
    private val core = object : CoreClient by stub {
        override suspend fun searchRemote(
            query: String, provider: String?, limit: UInt, more: CatalogSearchListener,
        ): FfiRemoteCatalogResults {
            asked += query
            return catalogRows(tracks = List(30) { catalogSong("Tidal Memory $it") }).copy(query = query)
        }

        override suspend fun directSearchServices() = listOf(FfiDirectService("slskd", "Soulseek", false))
    }
    private lateinit var vm: MainViewModel

    @Before
    fun setUp() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app.packageManager).addActivityIfNotPresent(ComponentName(app, TurningActivity::class.java))
        shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
        Dispatchers.setMain(dispatcher)
        vm = MainViewModel(app)
        vm.coreClientProvider = { core }
        vm.ioDispatcher = dispatcher
        settleUntil { !vm.uiState.value.isBooting }
        // Writes to the recent searches, after which what is stored replaces the settings.
        vm.submitSearch("tidal")
        settleUntil { "tidal" in vm.uiState.value.config.recentSearches }
        vm.updateUiStateForTest {
            it.copy(
                isBooting = false,
                selectedTab = AppTab.SEARCH,
                config = it.config.copy(
                    serverUrl = "https://soulbeet.example",
                    authKind = StoredAuthKind.BEARER,
                    authToken = "token",
                    offlineOnly = false,
                ),
            )
        }
    }

    @After
    fun tearDown() {
        // A write left halfway blocks every test after this one.
        vm.clearRecentSearches()
        settleUntil { vm.uiState.value.config.recentSearches.isEmpty() }
        SoulbeetMediaRepository.shared.reset()
        Dispatchers.resetMain()
    }

    /** What is stored on the phone is read by a thread of its own. */
    private fun settle() = repeat(20) {
        dispatcher.scheduler.runCurrent()
        Thread.sleep(5)
    }

    private fun settleUntil(isDone: () -> Boolean) {
        for (turn in 1..100) if (!isDone()) pass()
        check(isDone())
    }

    private fun pass() {
        dispatcher.scheduler.advanceTimeBy(1_000)
        settle()
    }

    private fun show() {
        pass()
        compose.waitForIdle()
    }

    private fun press(node: SemanticsNodeInteraction) {
        node.performClick()
        show()
    }

    private fun view(name: String) = compose.onNode(hasText(name) and isSelectable())
    private val field get() = compose.onNode(hasSetTextAction())

    @Test
    fun sourcesKeepTheirPlaceWhenThePhoneIsTurnedAndBackShowsMusicAsItWasLeft() {
        TurningActivity.shown = { SoulbeetApp(vm) }
        ActivityScenario.launch(TurningActivity::class.java).use { phone ->
            show()
            view("Music").assertIsSelected()
            press(view("Tracks"))
            compose.onNode(hasScrollToIndexAction() and !isSelectable()).performScrollToNode(hasText("Tidal Memory 20"))
            show()
            val row = compose.onNodeWithText("Tidal Memory 20")
            val before = row.fetchSemanticsNode().boundsInRoot
            compose.saveScreen("app-music")

            press(view("Sources"))
            field.performTextReplacement("tidal codes")
            show()
            phone.recreate()
            show()
            view("Sources").assertIsSelected()
            field.assert(hasText("tidal codes"))
            view("Files / Tracks").assertIsSelected()
            assertEquals("nothing was sent yet", emptyList<Any>(), stub.picks.opened)
            press(compose.onNode(hasText("Search sources") and hasClickAction()))
            compose.saveScreen("app-sources")
            assertEquals(
                listOf(FfiPickTarget.Words("tidal codes", FfiDirectScope.FILES, listOf("slskd"))),
                stub.picks.opened.map { it.target },
            )

            phone.onActivity { it.onBackPressedDispatcher.onBackPressed() }
            show()
            assertEquals("Back stays in Search", AppTab.SEARCH, vm.uiState.value.selectedTab)
            view("Music").assertIsSelected()
            field.assert(hasText("tidal"))
            assertEquals(SearchFilter.TRACKS, vm.uiState.value.searchFilter)
            assertEquals(before, row.fetchSemanticsNode().boundsInRoot)
            assertEquals("the catalog was asked once", listOf("tidal"), asked)
        }
    }
}
