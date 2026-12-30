package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppTab
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.FakeClipPhone
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.catalogArtist
import org.soulbeet.app.catalogRows
import org.soulbeet.app.catalogSong
import org.soulbeet.app.clipAnswer
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.CatalogSearchListener
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiClipReport.READY
import org.soulbeet.core.FfiClipReport.SOUNDING
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SleepTimerMode
import org.soulbeet.media.SleepTimerState
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** A preview in the whole app, and everything that ends it. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-rFR-w390dp-h844dp-xhdpi")
class ClipsAppTest {
    @get:Rule val compose = createEmptyComposeRule()

    private val dispatcher = StandardTestDispatcher()
    private val asked = mutableListOf<FfiClipAsk>()
    private var offers = true
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
        override suspend fun searchRemote(
            query: String, provider: String?, limit: UInt, more: CatalogSearchListener,
        ): FfiRemoteCatalogResults = catalogRows(
            tracks = List(30) { catalogSong("Tidal Memory $it").copy(key = "k$it") },
            artists = listOf(catalogArtist("Static Harbor")),
        ).copy(query = query)

        override suspend fun findClips(ask: FfiClipAsk) = clipAnswer(ask.keys).also { asked += ask }

        override suspend fun fetchBootstrap() =
            FfiClientBootstrap("u", "mira", false, null, 3u, null, false, null, null, null, catalogCovers = false, clips = offers)
    }
    private val phone = FakeClipPhone()
    private val device = FfiConnectDevice("web", "PC", FfiDevicePlatform.WEB, true, 1L, null)
    private lateinit var vm: MainViewModel

    private fun launch(check: (ActivityScenario<TurningActivity>) -> Unit) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app.packageManager).addActivityIfNotPresent(ComponentName(app, TurningActivity::class.java))
        shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
        Dispatchers.setMain(dispatcher)
        vm = MainViewModel(app)
        vm.coreClientProvider = { core }
        vm.ioDispatcher = dispatcher
        vm.clipClock = { dispatcher.scheduler.currentTime }
        vm.clipSound = { phone }
        vm.clipMusic = phone
        settleUntil { !vm.uiState.value.isBooting }
        vm.submitSearch("tidal")
        settleUntil { "tidal" in vm.uiState.value.config.recentSearches }
        vm.updateUiStateForTest {
            it.copy(
                isBooting = false,
                selectedTab = AppTab.SEARCH,
                config = it.config.copy(
                    serverUrl = "https://soulbeet.example", authKind = StoredAuthKind.BEARER, authToken = "token", offlineOnly = false,
                ),
            )
        }
        TurningActivity.shown = { SoulbeetApp(vm) }
        ActivityScenario.launch(TurningActivity::class.java).use {
            show()
            check(it)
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

    private fun show() = repeat(2) {
        compose.waitForIdle()
        pass()
        compose.waitForIdle()
    }

    private val buttons get() = compose.onAllNodesWithContentDescription("Preview Tidal Memory", substring = true)

    /** A preview that sounds, while the music waits. */
    private fun sounding() {
        phone.isUnderWay = true
        phone.told.clear()
        compose.onNodeWithContentDescription("Preview Tidal Memory 1").assertIsEnabled().performClick()
        phone.says(phone.addresses.size, READY, SOUNDING)
        compose.waitForIdle()
        compose.onNodeWithContentDescription("Stop preview of Tidal Memory 1").assertIsEnabled()
        phone.told.clear()
    }

    private fun assertEnded(name: String, goesOn: Boolean) {
        dispatcher.scheduler.runCurrent()
        compose.waitForIdle()
        dispatcher.scheduler.runCurrent()
        assertNull(name, vm.clips.ui.value.live)
        assertEquals(name, listOfNotNull("stop ${phone.addresses.size}", "go on".takeIf { goesOn }), phone.told)
    }

    @Test
    fun onlyRowsInSightAreAskedForAndWhateverTakesThemAwayEndsThePreview() = launch { activity ->
        val first = asked.single()
        assertEquals("FR" to "tidal", first.region to first.words)
        assertTrue("${first.keys}", "k0" in first.keys && "k29" !in first.keys)
        assertEquals("nothing is loaded before a tap", emptyList<String>(), phone.told)

        sounding()
        activity.recreate()
        show()
        assertEquals("turning the phone is no way out", "k1", vm.clips.ui.value.live?.key)
        vm.clips.leave()

        val ways = listOf<Triple<String, () -> Unit, () -> Unit>>(
            Triple("the page of an artist", { vm.openRemoteArtist(catalogArtist("Static Harbor")) }, vm::closeCatalogPages),
            Triple("a sheet", { vm.setShowSettingsSheet(true) }, { vm.setShowSettingsSheet(false) }),
            Triple("the music of a member", { vm.setShowConnectSheet(true) }, { vm.setShowConnectSheet(false) }),
            Triple("another tab", { vm.selectTab(AppTab.HOME) }, { vm.selectTab(AppTab.SEARCH) }),
            Triple("Sources", { compose.onNode(hasText("Sources") and isSelectable()).performClick() }, vm::closeSources),
        )
        for ((name, leave, comeBack) in ways) {
            sounding()
            leave()
            show()
            assertEnded(name, goesOn = true)
            comeBack()
            show()
        }
        assertEquals("what is known is not asked for again", 1, asked.size)
    }

    @Test
    fun forAServerWithoutThemThereIsNoButton() {
        offers = false
        launch {
            buttons.assertCountEquals(0)
            assertEquals(emptyList<FfiClipAsk>(), asked)
        }
    }

    @Test
    fun whatTheListenerOrTheAppDoesToTheMusicWins() = launch {
        val ways = mapOf<String, () -> Unit>(
            "play" to { vm.togglePlayPause() },
            "next" to { vm.skipNext() },
            "the sleep timer" to {
                SoulbeetMediaRepository.shared.updateSleepTimer(SleepTimerState(SleepTimerMode.DURATION))
                dispatcher.scheduler.runCurrent()
                SoulbeetMediaRepository.shared.updateSleepTimer(SleepTimerState())
            },
            "another device" to { vm.updateUiStateForTest { it.copy(awayDevice = device) } },
        )
        for ((name, happen) in ways) {
            sounding()
            happen()
            assertEnded(name, goesOn = false)
        }
        buttons.assertCountEquals(0)
        compose.onAllNodesWithContentDescription("Stop preview", substring = true).assertCountEquals(0)
        vm.updateUiStateForTest { it.copy(awayDevice = null) }
        show()
        sounding()
        vm.disconnectSession()
        assertEnded("signing out", goesOn = false)
        assertEquals(emptyMap<Long, Any>(), vm.clips.ui.value.rows)
    }

    @Test
    fun offlineAndOutOfSight() = launch {
        sounding()
        vm.clips.putAway()
        assertEnded("the app put away", goesOn = true)
        vm.onAppForegrounded()
        show()
        sounding()
        vm.setOfflineOnly(true)
        settleUntil { vm.uiState.value.config.offlineOnly }
        assertEnded("offline", goesOn = true)
        vm.setOfflineOnly(false)
        settleUntil { !vm.uiState.value.config.offlineOnly }
    }

    @Test
    fun rowsThatComeIntoSightAreAskedForThen() = launch {
        compose.onNode(hasText("Tracks") and isSelectable()).performClick()
        show()
        compose.onNode(hasScrollToIndexAction() and !isSelectable()).performScrollToNode(hasText("Tidal Memory 22"))
        show()
        assertTrue("${asked.map { it.keys }}", asked.any { "k20" in it.keys })
        assertEquals("no song twice", asked.sumOf { it.keys.size }, asked.flatMap { it.keys }.toSet().size)
    }
}
