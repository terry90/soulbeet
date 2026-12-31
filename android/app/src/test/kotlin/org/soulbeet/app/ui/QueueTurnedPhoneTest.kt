package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.os.Looper
import android.view.inspector.WindowInspector
import androidx.compose.ui.platform.ViewRootForTest
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createEmptyComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.platform.app.InstrumentationRegistry
import java.lang.reflect.Proxy
import java.time.Duration
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.util.ReflectionHelpers
import org.soulbeet.app.AnsweringServer
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.FakeQueueCuts
import org.soulbeet.app.MainActivity
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.R
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.queueState
import org.soulbeet.app.queueTrack
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** Turning the phone makes the activity again and keeps the view model, so the whole app runs here. */
@RunWith(ParameterizedRobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class QueueTurnedPhoneTest(private val letters: Float) {
    @get:Rule val compose = createEmptyComposeRule()

    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val server = AnsweringServer()
    private val titles = listOf("Opener", "Moth Lantern", "Cold Frame") + (1..30).map { "Song $it" }
    private val windows = Class.forName("android.view.WindowManagerGlobal")
    private val cuts = FakeQueueCuts()
    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private lateinit var vm: MainViewModel

    @Before
    fun setUp() {
        SoulbeetCoreProvider.clear()
        // No player answers here.
        shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
        InstrumentationRegistry.getInstrumentation().setInTouchMode(true)
        letWindowsKnowOfTheTouch()
    }

    /** Robolectric tells only the views. A window that does not know gives its first field the focus. */
    private fun letWindowsKnowOfTheTouch() {
        val type = Class.forName("android.view.IWindowManager")
        val service = windows.getMethod("getWindowManagerService").invoke(null)
        val touched = Proxy.newProxyInstance(type.classLoader, arrayOf(type)) { _, method, args ->
            if (method.name == "isInTouchMode") true else method.invoke(service, *args.orEmpty())
        }
        ReflectionHelpers.setStaticField(windows, "sWindowManagerService", touched)
    }

    @After
    fun tearDown() {
        ReflectionHelpers.setStaticField(windows, "sWindowManagerService", null)
        store("the sign-out") { clearSession() }
        SoulbeetMediaRepository.shared.setPendingDropTrackIds(emptySet())
        SoulbeetCoreProvider.clear()
    }

    private fun text(id: Int, vararg args: Any) = app.getString(id, *args)

    private fun button(id: Int) = compose.onNodeWithText(text(id))

    private fun waitUntil(what: String, done: () -> Boolean) {
        val end = System.nanoTime() + 10_000_000_000
        while (!done()) {
            assertTrue("waited in vain for $what", System.nanoTime() < end)
            shadowOf(Looper.getMainLooper()).idle()
            Thread.sleep(10)
        }
        compose.waitForIdle()
    }

    /** Blocking this thread would wait for ever when the app is in the middle of a write, which ends here. */
    private fun store(what: String, write: suspend AppPreferencesStore.() -> Unit) {
        val written = CoroutineScope(Dispatchers.IO).async { AppPreferencesStore(app).write() }
        waitUntil(what) { written.isCompleted }
        runBlocking { written.await() }
    }

    private fun pass(seconds: Long) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofSeconds(seconds))
        compose.waitForIdle()
    }

    private fun showQueue(titles: List<String>) {
        vm.updateUiStateForTest {
            queueState(titles, playing = 1).copy(
                // Nobody listens there, so nothing leaves this machine.
                config = server.signedIn.copy(serverUrl = "http://127.0.0.1:9"),
                isBooting = false,
                showNowPlayingSheet = true,
                showQueueSheet = true,
                // What still waits for Undo goes on. Without it the app would take a noted drop for a
                // left over one and send it on its next look.
                removals = it.removals,
                undoNotice = it.undoNotice,
            )
        }
        cuts.queue = vm.uiState.value.playback.queueTrackIds
        compose.waitForIdle()
    }

    /** New qualifiers put the letters back to their normal size. */
    private fun hold(side: String) {
        RuntimeEnvironment.setQualifiers(side)
        RuntimeEnvironment.setFontScale(letters)
    }

    /** Opens the queue in the app. [turn] goes to the side and back. */
    private fun inTheApp(test: (turn: (check: () -> Unit) -> Unit) -> Unit) {
        hold("+w390dp-h844dp-port")
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            scenario.onActivity { vm = ViewModelProvider(it)[MainViewModel::class.java] }
            vm.coreClientProvider = { core }
            vm.queueCuts = cuts
            vm.apiClient = server.client(200, """{"can_delete":true}""")
            waitUntil("the start") { !vm.uiState.value.isBooting }
            // The stored settings arrive later and would replace the account.
            val mark = System.nanoTime()
            store("the mark") { setCacheMaxAudioBytes(mark) }
            waitUntil("the settings") { vm.uiState.value.config.cacheMaxAudioBytes == mark }
            showQueue(titles)
            compose.focusSheet()
            test { check ->
                for (side in listOf("+w844dp-h390dp-land", "+w390dp-h844dp-port")) {
                    hold(side)
                    scenario.recreate()
                    scenario.onActivity { assertEquals(vm, ViewModelProvider(it)[MainViewModel::class.java]) }
                    compose.waitForIdle()
                    check()
                }
            }
        }
    }

    @Test
    fun aWaitingUndoStaysAndEveryRemovalIsSentOnce() = inTheApp { turn ->
        button(R.string.modal_edit).performClick()
        vm.dropDiscoveryTrackWithUndo("s1", "Moth Lantern", "d1")
        vm.confirmGuardedRemoval(
            DeleteGuardPreviewUi(
                songId = "s2", trackTitle = "Slow Harbour", trackArtist = "Artist", isPendingDiscovery = false,
                discoveryTrackId = null, canDelete = true, soleOwner = true, otherListeners = emptyList(),
                ownPlaylists = emptyList(), blockReason = null,
            ),
        )
        compose.onNodeWithContentDescription(text(R.string.player_remove_track_from_queue_aria, "Cold Frame")).performClick()
        showQueue(titles - "Cold Frame")
        val waiting = checkNotNull(vm.uiState.value.undoNotice)
        val asked = cuts.copies.size
        assertEquals(listOf("s1", "s2"), vm.uiState.value.removals.map { it.trackId })
        turn {
            assertEquals("the five seconds go on", waiting.deadlineMs, vm.uiState.value.undoNotice?.deadlineMs)
            button(R.string.modal_undo).assertIsDisplayed()
            button(R.string.modal_done).assertExists()
        }
        assertTrue("nothing is sent before its time", core.enqueuedMutations.isEmpty())
        assertTrue(cuts.restored.isEmpty() && cuts.forgotten.isEmpty())

        button(R.string.modal_undo).performClick()
        assertEquals(listOf(waiting.key), cuts.restored)
        turn { assertNotNull(vm.uiState.value.undoNotice) }
        pass(seconds = 6)
        waitUntil("both removals") { core.enqueuedMutations.size == 2 && vm.uiState.value.removals.isEmpty() }
        turn { assertNull(vm.uiState.value.undoNotice) }
        pass(seconds = 6)
        val sent = core.enqueuedMutations.map { (it as FfiOutboxMutation.Drop).songId }
        assertEquals("sent once each", listOf("s1", "s2"), sent.sorted())
        // The rows go with the outbox. Once more would take away a song that the server kept.
        assertEquals(emptyList<String>(), core.deletedTrackIds)
        assertEquals(1, cuts.restored.size)
        assertEquals(1, cuts.entries.size)
        assertEquals(asked, cuts.copies.size)
        assertTrue("only an app that closes sends it itself", server.sent.none { (path, _) -> path == "/api/curation/drop" })
    }

    private fun change(to: AppUiState.() -> AppUiState) {
        compose.runOnIdle { vm.updateUiStateForTest { it.to() } }
        compose.waitForIdle()
    }

    /** One notice, in the window that lies on top of all, and its Undo works. */
    private fun assertUndoInFront(what: String) {
        pass(seconds = 1)
        vm.dropDiscoveryTrackWithUndo("s1", "Moth Lantern", "d1")
        compose.waitForIdle()
        val undo = button(R.string.modal_undo)
        val window = (undo.fetchSemanticsNode(what).root as ViewRootForTest).view.rootView
        assertSame(what, WindowInspector.getGlobalWindowViews().last(), window)
        undo.assertIsDisplayed().performClick()
        assertNull(what, vm.uiState.value.undoNotice)
        change { copy(notice = null) }
    }

    /** Opens these sheets in this order. */
    private fun assertTheWindowInFrontHasIt(vararg ways: String) = inTheApp { turn ->
        val album = ContainerDetailUi(
            id = "night-garden", kind = ContainerKind.ALBUM, title = "Night Garden", subtitle = "Hollow Pines",
            comment = null, coverArtId = null, pinTarget = null, isPinned = false,
            tracks = List(3) { queueTrack("Track $it") },
        )
        val sheets = mapOf<String, AppUiState.() -> AppUiState>(
            "player" to { copy(showNowPlayingSheet = true) },
            "queue" to { copy(showQueueSheet = true) },
            "album" to { copy(selectedContainer = album) },
        )
        for (way in ways) {
            change { copy(showNowPlayingSheet = false, showQueueSheet = false, selectedContainer = null) }
            way.split(" ").mapNotNull(sheets::get).forEach(::change)
            assertUndoInFront("opened: $way")
            turn { assertUndoInFront("turned: $way") }
        }
        assertTrue(core.enqueuedMutations.isEmpty())
    }

    @Test
    fun theWindowInFrontShowsTheOnlyNotice() = assertTheWindowInFrontHasIt("", "player", "album")

    // The widget opens the player above an album too.
    @Test
    fun theOneInFrontOfTwoSheetsShowsTheOnlyNotice() = assertTheWindowInFrontHasIt("player queue", "player album", "album player")

    @Test
    fun theOneInFrontOfThreeSheetsShowsTheOnlyNotice() = assertTheWindowInFrontHasIt("album player queue", "player queue album")

    @Test
    fun theDialogOfASongStaysAtItsSongFarDownTheList() = inTheApp { turn ->
        button(R.string.modal_edit).performClick()
        val handle = text(R.string.player_move_song, "Song 25")
        compose.onAllNodes(hasScrollToIndexAction()).onLast().performScrollToNode(hasText("Song 25"))
        compose.onNodeWithContentDescription(handle).performClick()
        turn {
            button(R.string.player_move_down).performScrollTo().assertIsDisplayed()
            compose.onNodeWithText(text(R.string.player_queue_place, 28, titles.size)).assertExists()
        }
    }

    @Test
    fun aPlaylistThatIsBeingSavedIsSentOnce() = inTheApp { turn ->
        val saved = mutableListOf<String>()
        val answer = CompletableDeferred<Result<String>>()
        vm.createPlaylistRequest = { _, name, _ ->
            saved += name
            answer.await()
        }
        vm.startSavingQueue()
        compose.waitForIdle()
        compose.focusSheet()
        val field = compose.onNodeWithContentDescription(text(R.string.playlists_name_label))
        field.assertIsFocused()
        field.performTextReplacement("Evening")
        button(R.string.settings_save).performClick()
        turn {
            // The keyboard would cover what the turned phone still shows.
            field.assertIsNotFocused()
            button(R.string.modal_saving).performClick()
        }
        answer.complete(Result.success("Evening"))
        waitUntil("the end of saving") { vm.uiState.value.saveQueue == null }
        turn { field.assertDoesNotExist() }
        assertEquals(listOf("Evening"), saved)
    }

    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "letters {0}")
        fun sizes(): List<Array<Any>> = listOf(arrayOf(1f), arrayOf(2f))
    }
}
