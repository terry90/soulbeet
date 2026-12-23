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
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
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
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.widget.SoulbeetGlanceWidgetReceiver
import org.soulbeet.app.widget.SoulbeetWidgetPrefs
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.widget.WidgetContextAction
import org.soulbeet.app.widget.WidgetDropAction
import org.soulbeet.app.widget.WidgetNextAction
import org.soulbeet.app.widget.WidgetPlayPauseAction
import org.soulbeet.app.widget.WidgetRetryAction
import org.soulbeet.app.widget.WidgetSong
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaRepository

/** Android ended the app, and the widget still shows the song of another device. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class WidgetWithoutScreenTest {
    private val dispatcher = StandardTestDispatcher()
    private val app = ApplicationProvider.getApplicationContext<Application>()

    @Before
    fun setUp() = Dispatchers.setMain(dispatcher)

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

    // The same with a core and a room of devices.

    private val stub = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private val repository = SoulbeetMediaRepository()
    private var tv: FfiPlaybackSnapshot? = playing("a", "b", "a")
    private var answers = true
    private var updates = 1_000L

    private fun playing(vararg queue: String, isPlaying: Boolean = true) =
        remoteSnapshot(queue.toList(), playing = isPlaying)

    private fun room(connected: Boolean = true) = FfiConnectState(
        connected = connected,
        devices = tv?.let { listOf(FfiConnectDevice("tv", "Living room", FfiDevicePlatform.ANDROID, true, 1_000L, it)) }.orEmpty(),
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
        override suspend fun connectWs(heartbeatIntervalSecs: ULong) = hears(room())
        override suspend fun listDiscoveryTriage(pendingOnly: Boolean) = listOf(pickRow)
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

    /** A new process: only what was written down is still there. */
    private fun TestScope.newProcess(): ControlledDevice {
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
        controller.controlled.goOnWithoutScreen()
        runCurrent()
        return controller.controlled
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
        WidgetPlayPauseAction().press(id)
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
        endedWhileControlling()
        WidgetPlayPauseAction().press(id)
        assertEquals("it is paused already", emptyList<Any>(), stub.sentCommands)

        tv = playing("c", "d")
        endedWhileControlling()
        WidgetNextAction().press(id)
        assertEquals("the song that was seen is over", emptyList<Any>(), stub.sentCommands)
        assertEquals("c", shown.currentTrackId)
        assertNull(shadowOf(app).nextStartedActivity)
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

        endedWhileControlling(isPending = false)
        WidgetContextAction().press(id, *own)
        assertEquals(listOf<Any>(FfiOutboxMutation.Star("a", null)), stub.enqueuedMutations)
        assertEquals(true, shown.isStarred)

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
    fun aDeviceThatIsNotThereOpensTheAppWithAWord() = runTest(dispatcher) {
        val id = widgetOf("Living room")
        tv = null
        for (button in listOf(WidgetPlayPauseAction(), WidgetNextAction(), WidgetDropAction())) {
            val controlled = endedWhileControlling()
            button.press(id, *pick)
            assertEquals("Couldn’t reach Living room. Nothing was changed.", controlled.words.value)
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
        val shownPlayers = List(3) {
            tv = checkNotNull(tv).copy(positionMs = (5_000L * it).toULong(), updatedAtMs = ++updates)
            hears(room())
            runCurrent()
            ControlledPlayer.current.value
        }
        saved.unregisterOnSharedPreferenceChangeListener(listener)
        assertEquals("b", shown.currentTrackId)
        assertEquals(1, writes)
        assertEquals("the widget hears of it once", 1, shownPlayers.distinct().size)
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
