package org.soulbeet.app

import android.app.Application
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProviderInfo
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.SharedPreferences
import androidx.glance.GlanceId
import androidx.glance.action.ActionParameters
import androidx.glance.action.actionParametersOf
import androidx.glance.appwidget.GlanceAppWidgetManager
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.state.updateAppWidgetState
import androidx.glance.state.PreferencesGlanceStateDefinition
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.robolectric.shadows.ShadowToast
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.widget.SoulbeetGlanceWidgetReceiver
import org.soulbeet.app.widget.SoulbeetWidgetPrefs
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.widget.WidgetContextAction
import org.soulbeet.app.widget.WidgetDropAction
import org.soulbeet.app.widget.WidgetNextAction
import org.soulbeet.app.widget.WidgetPlaybackSnapshot
import org.soulbeet.app.widget.WidgetPlayPauseAction
import org.soulbeet.app.widget.WidgetRetryAction
import org.soulbeet.app.widget.WidgetSong
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiMoveReceipt
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.newMove
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaRepository
import java.util.concurrent.TimeUnit

/** Android ended the app, and the widget still shows the song of another device. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class WidgetWithoutScreenTest {
    private val dispatcher = StandardTestDispatcher()
    private val app = ApplicationProvider.getApplicationContext<Application>()

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
        // The clock starts again with each test, so a Drop drawn in an earlier one still waits. One
        // drawn now is old enough a second later.
        SoulbeetWidgetUpdater.drawn(WidgetPlaybackSnapshot())
        SoulbeetWidgetUpdater.drawn(WidgetPlaybackSnapshot(trackId = "drawn", offersDrop = true, isPendingDiscovery = true))
        ShadowSystemClock.advanceBy(1, TimeUnit.SECONDS)
    }

    @After
    fun tearDown() {
        ControlledPlayer.show(null)
        Dispatchers.resetMain()
    }

    private var widgets = 0

    private suspend fun widgetOf(deviceName: String): GlanceId {
        val provider = AppWidgetProviderInfo().apply { provider = ComponentName(app, SoulbeetGlanceWidgetReceiver::class.java) }
        shadowOf(AppWidgetManager.getInstance(app)).addBoundWidget(++widgets, provider)
        val id = GlanceAppWidgetManager(app).getGlanceIdBy(widgets)
        updateAppWidgetState(app, PreferencesGlanceStateDefinition, id) { prefs ->
            prefs.toMutablePreferences().apply {
                this[SoulbeetWidgetPrefs.KEY_IS_SIGNED_IN] = true
                this[SoulbeetWidgetPrefs.KEY_TRACK_ID] = "a"
                this[SoulbeetWidgetPrefs.KEY_TITLE] = "Winter Nocturne"
                this[SoulbeetWidgetPrefs.KEY_IS_PLAYING] = true
                this[SoulbeetWidgetPrefs.KEY_DEVICE_NAME] = deviceName
            }
        }
        return id
    }

    private val pick = arrayOf<ActionParameters.Pair<out Any>>(WidgetSong.TRACK_ID to "a", WidgetSong.PENDING to true)
    private val own = arrayOf<ActionParameters.Pair<out Any>>(WidgetSong.TRACK_ID to "a", WidgetSong.STARRED to false)
    private val pause = arrayOf<ActionParameters.Pair<out Any>>(WidgetSong.PLAYING to true)
    private val play = arrayOf<ActionParameters.Pair<out Any>>(WidgetSong.PLAYING to false)
    private val buttons: Map<ActionCallback, Array<ActionParameters.Pair<out Any>>> = mapOf(
        WidgetPlayPauseAction() to emptyArray(),
        WidgetRetryAction() to emptyArray(),
        WidgetNextAction() to emptyArray(),
        WidgetContextAction() to pick,
        WidgetContextAction() to own,
        WidgetDropAction() to pick,
    )

    private suspend fun ActionCallback.press(id: GlanceId, vararg song: ActionParameters.Pair<out Any>) =
        onAction(app, id, actionParametersOf(*song))

    /** What reached the player of this phone. */
    private fun mediaButtons() = shadowOf(app).broadcastIntents.filter { it.action == Intent.ACTION_MEDIA_BUTTON }

    @Test
    fun noButtonStartsThisPhoneForASongOfAnotherDevice() = runTest(dispatcher) {
        for ((button, song) in buttons) {
            val name = "${button::class.simpleName} ${song.size}"
            val id = widgetOf(deviceName = "Living room")
            shadowOf(app).clearNextStartedActivities()
            button.press(id, *song)
            assertEquals(name, emptyList<Intent>(), mediaButtons())
            assertNotNull("$name opens the app", shadowOf(app).nextStartedActivity)
        }
    }

    @Test
    fun theButtonsStartThisPhoneForItsOwnSong() = runTest(dispatcher) {
        WidgetPlayPauseAction().press(widgetOf(deviceName = ""))
        assertEquals(1, mediaButtons().size)
    }

    @Test
    fun pauseDoesNotRestartThePhoneWhenItsPlayerIsGone() = runTest(dispatcher) {
        val id = widgetOf(deviceName = "")
        repeat(2) { WidgetPlayPauseAction().press(id, *pause) }
        assertEquals(emptyList<Intent>(), mediaButtons())
        WidgetPlayPauseAction().press(id, *play)
        assertEquals(1, mediaButtons().size)
    }

    @Test
    fun pauseDuringRetryDoesNotRestartThePhoneWhenItsPlayerIsGone() = runTest(dispatcher) {
        val id = widgetOf(deviceName = "")
        WidgetRetryAction().press(id, *pause)
        assertEquals(emptyList<Intent>(), mediaButtons())
        WidgetRetryAction().press(id, *play)
        assertEquals(1, mediaButtons().size)
    }

    // The same with a core and a room of devices.

    private val stub = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private val repository = SoulbeetMediaRepository()
    private var tv: FfiPlaybackSnapshot? = playing("a", "b", "a")
    private var answers = true
    private var line = CompletableDeferred(Unit)
    private var updates = 1_000L
    private var isSeasonal = false

    private fun playing(vararg queue: String, isPlaying: Boolean = true) =
        remoteSnapshot(queue.toList(), playing = isPlaying)

    private var tvName = "Living room"

    private fun room(connected: Boolean = true) = FfiConnectState(
        connected = connected,
        devices = tv?.let { listOf(FfiConnectDevice("tv", tvName, FfiDevicePlatform.ANDROID, true, 1_000L, it)) }.orEmpty(),
        activeDeviceId = "tv",
        snapshots = emptyMap(),
    )

    private fun hears(state: FfiConnectState) = checkNotNull(stub.capturedEventListener).onConnectStateChanged(state)

    private val pickRow = FfiDiscoveryTrack(
        id = "row-a", songId = "a", artist = "Luma Drift", title = "Winter Nocturne", album = "Solstice Echoes",
        folderPath = null, profileSlug = null, mixSlug = null, status = "pending", createdAt = "2026-12-01T12:00:00Z",
        expiresAt = null, reasonJson = null, excludeFromCoreTaste = false, updatedAt = 1L,
    )

    private val core = object : CoreClient by stub {
        override suspend fun connectState() = room()
        override suspend fun connectWs(heartbeatIntervalSecs: ULong) {
            line.await()
            hears(room())
        }
        override suspend fun listDiscoveryTriage(pendingOnly: Boolean) = listOf(pickRow)
        override suspend fun getTrack(trackId: String) =
            sampleTrack(trackId, "Winter Nocturne", "Luma Drift").copy(isDiscovery = isSeasonal, isSeasonal = isSeasonal)
        override suspend fun connectSendCommand(targetDeviceId: String, command: FfiConnectCommand) {
            stub.connectSendCommand(targetDeviceId, command)
            if (!answers) return
            val now = checkNotNull(tv)
            tv = when (command) {
                FfiConnectCommand.Pause -> now.copy(isPlaying = false)
                FfiConnectCommand.Next -> playing("b", "a")
                is FfiConnectCommand.RemoveFromQueue -> playing("b")
                else -> now
            }.copy(updatedAtMs = ++updates)
            hears(room())
        }
    }

    private fun TestScope.newProcess(): ControlledDevice = newController().controlled

    /** A new process: only what was written down is still there. */
    private fun TestScope.newController(): SoulbeetConnectController {
        ControlledPlayer.show(null)
        val controller = SoulbeetConnectController(
            appContext = app,
            appScope = backgroundScope,
            playbackBridge = ConnectRemoteControlTest.FakeConnectPlaybackBridge(),
            mediaRepository = repository,
            ioDispatcher = dispatcher,
            mainDispatcher = dispatcher,
            coreAwaitProvider = { core },
            coreGetProvider = { core },
            configProvider = { PersistedAppConfig(serverUrl = "http://home", authKind = StoredAuthKind.BEARER, authToken = "t") },
        )
        controller.attachCore(core)
        controller.goOnWithoutScreen()
        runCurrent()
        return controller
    }

    /** The app controlled the TV and showed this song, then Android ended it. */
    private fun TestScope.endedWhileControlling(isPending: Boolean = true): ControlledDevice {
        val shown = MediaPlaybackUiState(
            currentTrackId = "a", title = "Winter Nocturne", isPlaying = true, isPendingDiscovery = isPending,
            sourceLabel = "Living room", isRemoteControlling = true,
        )
        newProcess().showOnScreen(ControlledPlayer("tv", shown, {}, {}, { _, _ -> }))
        stub.sentCommands.clear()
        stub.enqueuedMutations.clear()
        shadowOf(app).clearNextStartedActivities()
        return newProcess()
    }

    /** The [press] starts the process, which has not heard of the device yet. */
    private suspend fun TestScope.endedWhileControlling(press: suspend () -> Unit) {
        line = CompletableDeferred()
        endedWhileControlling()
        val pressed = launch { press() }
        runCurrent()
        line.complete(Unit)
        pressed.join()
    }

    private val shown get() = checkNotNull(ControlledPlayer.current.value).playback

    @Test
    fun aNewProcessStillKnowsTheDeviceAndItsSong() = runTest(dispatcher) {
        endedWhileControlling()
        assertEquals("a", shown.currentTrackId)
        assertEquals("Living room", shown.sourceLabel)
        assertEquals("nobody decides about the song here", true, repository.playbackState.value.isRemoteControlling)
    }

    @Test
    fun theButtonsReachTheDeviceWithoutAScreen() = runTest(dispatcher) {
        endedWhileControlling()
        val id = widgetOf("Living room")
        WidgetPlayPauseAction().press(id, *pause)
        assertEquals(listOf("tv" to FfiConnectCommand.Pause), stub.sentCommands)
        assertEquals(false, shown.isPlaying)

        tv = playing("a", "b")
        endedWhileControlling()
        WidgetNextAction().press(id)
        assertEquals(listOf("tv" to FfiConnectCommand.Next), stub.sentCommands)
        assertEquals("b", shown.currentTrackId)

        assertEquals(emptyList<Intent>(), mediaButtons())
        assertNull(shadowOf(app).nextStartedActivity)
    }

    @Test
    fun whatHasHappenedThereMeanwhileIsNotUndone() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        tv = playing("a", isPlaying = false)
        endedWhileControlling { WidgetPlayPauseAction().press(id, *pause) }
        assertEquals("it is paused already", emptyList<Any>(), stub.sentCommands)

        tv = playing("c", "d")
        endedWhileControlling { WidgetNextAction().press(id) }
        assertEquals("the song that was seen is over", emptyList<Any>(), stub.sentCommands)
        assertEquals("c", shown.currentTrackId)
        assertNull(shadowOf(app).nextStartedActivity)
    }

    @Test
    fun nextDoesNotSkipANewSongBeforeTheWidgetRedraws() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        endedWhileControlling()
        tv = playing("c", "d")
        hears(room())
        runCurrent()
        assertEquals("c", shown.currentTrackId)

        WidgetNextAction().press(id, WidgetSong.TRACK_ID to "a")
        assertEquals(emptyList<Any>(), stub.sentCommands)
        WidgetNextAction().press(id, WidgetSong.TRACK_ID to "c")
        assertEquals(listOf("tv" to FfiConnectCommand.Next), stub.sentCommands)
    }

    @Test
    fun aDecisionIsAboutTheSongThatWasShown() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        endedWhileControlling()
        WidgetContextAction().press(id, *pick)
        WidgetContextAction().press(id, *pick)
        assertEquals(listOf<Any>(FfiOutboxMutation.Keep("a", "row-a", null)), stub.enqueuedMutations)
        assertEquals("Keep there", false, shown.isPendingDiscovery)
        hears(room())
        runCurrent()
        assertEquals("the device has not heard of it yet", false, shown.isPendingDiscovery)

        val waits = tv
        tv = waits?.copy(isPendingDiscovery = false)
        endedWhileControlling(isPending = false)
        WidgetContextAction().press(id, *own)
        assertEquals(listOf<Any>(FfiOutboxMutation.Star("a", null)), stub.enqueuedMutations)
        assertEquals(true, shown.isStarred)

        tv = waits
        endedWhileControlling()
        repeat(2) { WidgetDropAction().press(id, *pick) }
        assertEquals(
            listOf<Any>("tv" to FfiConnectCommand.RemoveFromQueue(2u, "a"), "tv" to FfiConnectCommand.RemoveFromQueue(0u, "a")),
            stub.sentCommands,
        )
        assertEquals(listOf<Any>(FfiOutboxMutation.Drop("a", "row-a", confirmDelete = false)), stub.enqueuedMutations)
        assertEquals("b", shown.currentTrackId)
        assertNull(shadowOf(app).nextStartedActivity)
    }

    @Test
    fun theHeartOfASeasonalSongThereSaysWhatItDid() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        val heart = arrayOf(*own, WidgetSong.SEASONAL to true)
        isSeasonal = true
        tv = tv?.copy(isPendingDiscovery = false)
        endedWhileControlling(isPending = false)
        assertEquals("the library here knows the song", true, shown.isSeasonal)
        assertEquals(listOf("a", true), notification?.song?.run { listOf(currentTrackId, isSeasonal) })

        WidgetContextAction().press(id, *heart)
        assertEquals(listOf<Any>(FfiOutboxMutation.Star("a", null)), stub.enqueuedMutations)
        assertEquals("Added to favorites and your library", ShadowToast.getTextOfLatestToast())
        assertEquals(listOf(true, false), listOf(shown.isStarred, shown.isSeasonal))
        hears(room())
        runCurrent()
        assertEquals("the device has not heard of it yet", false, shown.isSeasonal)

        ShadowToast.reset()
        WidgetContextAction().press(id, *heart)
        assertEquals("the second press changes nothing", 0, ShadowToast.shownToastCount())
    }

    @Test
    fun aDeviceThatIsNotThereOpensTheAppWithAWord() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        tv = null
        for (button in listOf(WidgetPlayPauseAction(), WidgetNextAction(), WidgetDropAction())) {
            val controlled = endedWhileControlling()
            button.press(id, *pick)
            assertEquals("Couldn’t reach Living room. Nothing was changed.", controlled.words.value?.message)
            assertNotNull(shadowOf(app).nextStartedActivity)
            assertEquals(emptyList<Any>(), stub.sentCommands)
            assertEquals("nothing is dropped", emptyList<Any>(), stub.enqueuedMutations)
            assertEquals(emptyList<Intent>(), mediaButtons())
        }
        endedWhileControlling()
        WidgetContextAction().press(id, *pick)
        assertEquals("a song is kept all the same", 1, stub.enqueuedMutations.size)
    }

    /** Whether the widget says that a press did not arrive. */
    private val saysNotReached: Boolean
        get() {
            val there = checkNotNull(SoulbeetWidgetUpdater.shownPlayback(MediaPlaybackUiState(), ControlledPlayer.current.value))
            return SoulbeetWidgetUpdater.mapPlaybackState(there, true, notReached = ControlledPlayer.notReached.value).notReached
        }

    @Test
    fun theWidgetSaysItItselfWhenAPressDidNotArrive() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        val present = tv
        endedWhileControlling()
        assertEquals(false, saysNotReached)
        tv = null
        WidgetNextAction().press(id)
        assertEquals(true, saysNotReached)
        newProcess()
        assertEquals("a new process says it as well", true, saysNotReached)

        tv = present
        hears(room())
        runCurrent()
        assertEquals("the device is heard again", false, saysNotReached)

        val controlled = newProcess()
        tv = null
        WidgetNextAction().press(id)
        assertEquals(true, saysNotReached)
        assertNotNull(controlled.words.value)
        WidgetContextAction().press(id, *pick)
        assertEquals("this press worked", false, saysNotReached)
        assertNull("the app does not say it later", controlled.words.value)
    }

    @Test
    fun aDeviceThatRepeatsItselfIsWrittenDownOnce() = runTest(dispatcher) {
        endedWhileControlling()
        var writes = 0
        // Every write begins with an empty entry, told as null.
        val listener = SharedPreferences.OnSharedPreferenceChangeListener { _, key -> if (key == null) writes += 1 }
        val saved = app.getSharedPreferences("controlled_device", Context.MODE_PRIVATE)
        saved.registerOnSharedPreferenceChangeListener(listener)

        tv = playing("b", "a")
        // The place in the song changes each time. The notification needs it, the widget does not show it.
        val onTheWidget = List(3) {
            tv = checkNotNull(tv).copy(positionMs = (5_000L * it).toULong(), updatedAtMs = ++updates)
            hears(room())
            runCurrent()
            assertEquals(5_000L * it, notification?.positionMs?.invoke())
            SoulbeetWidgetUpdater.mapPlaybackState(shown, isSignedIn = true)
        }
        saved.unregisterOnSharedPreferenceChangeListener(listener)
        assertEquals("b", shown.currentTrackId)
        assertEquals(1, writes)
        assertEquals("the widget hears of it once", 1, onTheWidget.distinct().size)
    }

    @Test
    fun aConnectionThatBrokeWhileTheAppSleptDropsNothing() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        val controlled = endedWhileControlling()
        hears(room())
        answers = false
        WidgetDropAction().press(id, *pick)
        assertEquals(emptyList<Any>(), stub.enqueuedMutations)
        assertNotNull(controlled.words.value)
    }

    @Test
    fun aKeptSongBelongsOnlyToTheAccountThatKeptIt() = runTest(dispatcher) {
        val controlled = endedWhileControlling()
        tv = checkNotNull(tv).copy(isPendingDiscovery = true)
        controlled.heard(FfiCurationPatch("a", null, null, false, true))
        assertEquals(false, shown.isPendingDiscovery)
        controlled.forget()
        val pending = MediaPlaybackUiState(currentTrackId = "a", isPendingDiscovery = true, sourceLabel = "Living room")
        controlled.showOnScreen(ControlledPlayer("tv", pending, {}, {}, { _, _ -> }))
        controlled.goOnWithoutScreen(room())
        controlled.heard(room())
        runCurrent()
        assertEquals(true, shown.isPendingDiscovery)
    }

    @Test
    fun malformedSavedControlDoesNotStopTheNextLaunch() = runTest(dispatcher) {
        app.getSharedPreferences("controlled_device", Context.MODE_PRIVATE).edit()
            .putString("id", "tv").putString("playing", "true").commit()
        newController()
        assertNull(ControlledPlayer.current.value)
    }

    @Test
    fun malformedSavedMoveDoesNotStopTheNextLaunch() = runTest(dispatcher) {
        app.getSharedPreferences("open_move", Context.MODE_PRIVATE).edit()
            .putString("id", "move").putString("asked", "123").commit()
        assertNull(newController().moves.open.value)
    }

    @Test
    fun anOpenMoveOutlivesTheApp() = runTest(dispatcher) {
        val sent = playing("a", "b")
        val asked = newMove("m1", null, MoveEnd("tv", "Living room"), sent, 0uL)
        newController().moves.ask(asked)
        runCurrent()
        val next = newController()
        assertEquals(asked, next.moves.open.value)
        assertNull(ControlledPlayer.current.value)

        tv = sent.copy(receipt = FfiMoveReceipt("m1", settled = true), updatedAtMs = ++updates)
        hears(room())
        advanceTimeBy(MOVE_SHOWN_MS + 1)
        assertEquals("tv" to "a", ControlledPlayer.current.value?.deviceId to shown.currentTrackId)
        assertNull(next.moves.open.value)
        runCurrent()
        assertNull("it is over for good", newController().moves.open.value)
        assertEquals("Living room", shown.sourceLabel)
    }

    private fun passes(ms: Long) {
        ShadowSystemClock.advanceBy(ms, TimeUnit.MILLISECONDS)
        dispatcher.scheduler.advanceTimeBy(ms)
        dispatcher.scheduler.runCurrent()
    }

    private val notification
        get() = ControlledPlayer.current.value?.inNotification(app.resources) {}

    private fun TestScope.listens(state: FfiConnectState) {
        hears(state)
        runCurrent()
    }

    @Test
    fun aDeviceThatIsGoneIsNotSaidToPlay() = runTest(dispatcher) {
        tv = playing("a", "b").copy(positionMs = 60_000uL)
        val controlled = endedWhileControlling()
        passes(2_000)
        assertEquals("Playing on Living room · Artist", notification?.line)
        assertEquals(62_000L, notification?.positionMs?.invoke())

        val there = tv
        tv = null
        for (gone in listOf(room(), room(connected = false))) {
            listens(gone)
            passes(3_000)
            assertEquals(true, ControlledPlayer.current.value?.away)
            assertEquals("Reconnecting to Living room… · Artist", notification?.line)
            assertEquals("it does not hold the service in the foreground", false, notification?.song?.isPlaying)
            assertEquals("the place in the song stands still", 62_000L, notification?.positionMs?.invoke())
        }

        tv = there
        tvName = "Kitchen"
        listens(room())
        assertEquals("Playing on Kitchen · Artist", notification?.line)
        assertEquals(60_000L, notification?.positionMs?.invoke())
        assertNull(controlled.words.value)
    }

    @Test
    fun aDeviceThatComesBackWithAnEmptyPlayerIsThere() = runTest(dispatcher) {
        tv = playing("a", "b")
        endedWhileControlling()
        tv = null
        listens(room())
        assertEquals("Reconnecting to Living room… · Artist", notification?.line)

        val silent = FfiConnectDevice("tv", tvName, FfiDevicePlatform.ANDROID, true, 1_000L, null)
        listens(room().copy(devices = listOf(silent)))
        assertEquals("it has not said what it plays", true, ControlledPlayer.current.value?.away)
        passes(SILENT_DEVICE_COUNTS_AFTER_MS)
        assertEquals(false, ControlledPlayer.current.value?.away)
        assertEquals("Nothing playing on Living room", notification?.song?.title)
        assertNull(shown.currentTrackId)
        passes(2 * DEVICE_RETURNS_WITHIN_MS)
        assertNotNull("it is still controlled", ControlledPlayer.current.value)
    }

    @Test
    fun controlEndsWhenTheDeviceStaysAwayWithoutAScreenToo() = runTest(dispatcher) {
        val controlled = endedWhileControlling()
        listens(room(connected = false))
        passes(10 * DEVICE_RETURNS_WITHIN_MS)
        assertNotNull("the phone itself was away", ControlledPlayer.current.value)

        val there = tv
        tv = null
        listens(room())
        passes(DEVICE_RETURNS_WITHIN_MS - 1)
        tv = there
        listens(room())
        tv = null
        listens(room())
        passes(DEVICE_RETURNS_WITHIN_MS - 1)
        assertNotNull("it came back in between", ControlledPlayer.current.value)
        passes(1)
        assertNull(ControlledPlayer.current.value)
        assertEquals(false, repository.playbackState.value.isRemoteControlling)
        assertEquals("Living room disconnected. You’re back on this device.", controlled.words.value?.message)
        assertNull(shadowOf(app).nextStartedActivity)
        newProcess()
        assertNull("and it does not come back", ControlledPlayer.current.value)
    }

    @Test
    fun aNewProcessLooksForTheDeviceBeforeItSaysThatItPlays() = runTest(dispatcher) {
        endedWhileControlling()
        ControlledPlayer.show(null)
        val seen = mutableListOf<Boolean?>()
        backgroundScope.launch(UnconfinedTestDispatcher(testScheduler)) {
            ControlledPlayer.current.collect { seen += it?.away }
        }
        newController()
        assertEquals(listOf(null, true, false), seen)
        assertEquals("a", shown.currentTrackId)
    }

    @Test
    fun aPressForADeviceThatWasAwayDoesWhatItsButtonSaid() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        val there = tv
        endedWhileControlling()
        tv = null
        listens(room())
        tv = there
        WidgetPlayPauseAction().press(id, *play)
        assertEquals("the button said Play, and it plays", emptyList<Any>(), stub.sentCommands)

        // The app has heard that it is back before the widget is drawn again.
        listens(room())
        WidgetPlayPauseAction().press(id, *play)
        assertEquals("Play never pauses", emptyList<Any>(), stub.sentCommands)
    }

    @Test
    fun musicThatStartsHereEndsControl() = runTest(dispatcher) {
        endedWhileControlling()
        repository.updatePlaybackStatus(isPlaying = true, isBuffering = false, positionMs = 0, durationMs = 1)
        runCurrent()
        assertNull(ControlledPlayer.current.value)
        assertEquals(false, repository.playbackState.value.isRemoteControlling)
        newProcess()
        assertNull("and it does not come back", ControlledPlayer.current.value)
    }
}
