package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Bundle
import android.os.Looper
import android.view.KeyEvent
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.session.MediaController
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.SessionToken
import androidx.test.core.app.ApplicationProvider
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.VibePresetUi
import org.soulbeet.app.data.defaultVibePresets
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** A mood is pressed, its songs take long, and the listener does something else meanwhile. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class LateMoodTest {
    private val queued = listOf("a", "b", "c", "d")
    private val mix = listOf("mix-1", "mix-2")
    private val mood: VibePresetUi = defaultVibePresets().first()

    /** Answers `/api/vibe/preview` for a mix only once [answer] is called. */
    private class SlowServer(private val songs: List<String>) : AutoCloseable {
        private val socket = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        private val answered = CountDownLatch(1)
        val asked = AtomicBoolean(false)
        val url = "http://127.0.0.1:${socket.localPort}"

        init {
            thread(isDaemon = true) {
                while (!socket.isClosed) {
                    val client = runCatching { socket.accept() }.getOrNull() ?: break
                    thread(isDaemon = true) { runCatching { client.use(::serve) } }
                }
            }
        }

        private fun serve(client: Socket) {
            val input = client.getInputStream().bufferedReader()
            val path = input.readLine()?.split(" ")?.getOrNull(1) ?: return
            var length = 0
            while (true) {
                val line = input.readLine()
                if (line.isNullOrEmpty()) break
                if (line.startsWith("Content-Length:", ignoreCase = true)) length = line.substringAfter(":").trim().toInt()
            }
            val body = CharArray(length).also { var read = 0; while (read < length) read += input.read(it, read, length - read) }
            val isMix = path == "/api/vibe/preview" && String(body).contains("\"shuffle_seed\":")
            if (isMix) {
                asked.set(true)
                answered.await()
            }
            val tracks = songs.joinToString(",") { """{"song_id":"$it","title":"$it","artist":"Artist","owned":true}""" }
            val reply = if (path == "/api/vibe/preview") {
                """{"matching_count":142,"eligible_total":2384,"tier":"full_audio","summary":"","summary_tags":[],"generated_title":"","tracks":[$tracks]}"""
            } else {
                "{}"
            }.toByteArray()
            client.getOutputStream().run {
                val status = if (path == "/api/vibe/preview") "200 OK" else "404 Not Found"
                write("HTTP/1.1 $status\r\nContent-Type: application/json\r\nContent-Length: ${reply.size}\r\nConnection: close\r\n\r\n".toByteArray())
                write(reply)
                flush()
            }
        }

        fun answer() = answered.countDown()

        override fun close() {
            answer()
            socket.close()
        }
    }

    private suspend fun awaitMain(condition: () -> Boolean) = withTimeout(10_000) {
        while (!condition()) {
            shadowOf(Looper.getMainLooper()).idle()
            delay(1)
        }
    }

    private fun idleFor(ms: Long) = runBlocking {
        val until = System.nanoTime() + ms * 1_000_000
        while (System.nanoTime() < until) {
            shadowOf(Looper.getMainLooper()).idle()
            delay(1)
        }
    }

    private fun device(id: String, songs: List<String> = listOf("$id-1", "$id-2")): FfiConnectDevice = FfiConnectDevice(
        id, id, FfiDevicePlatform.WEB, true, 1L,
        buildPlaybackSnapshotFromState(
            MediaPlaybackUiState(currentTrackId = songs.first(), queueTrackIds = songs, isPlaying = true, durationMs = 180_000L),
            0L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF,
        ),
    )

    private fun reported(vararg devices: FfiConnectDevice) =
        FfiConnectState(true, devices.toList(), null, devices.associate { it.deviceId to it.snapshot!! })

    private suspend fun connect(app: Application, name: ComponentName, hints: Bundle): MediaController {
        val connecting = MediaController.Builder(app, SessionToken(app, name)).setConnectionHints(hints).buildAsync()
        awaitMain { connecting.isDone }
        return connecting.get()
    }

    private class Late(val queue: List<String>, val sent: List<String>)

    /** What plays the music on the phone: Endless and a lost connection move it past the session. */
    private var player: Player? = null

    private var service: SoulbeetMediaLibraryService? = null

    private var notification: MediaController? = null

    private var widget: MediaController? = null

    private fun pressOnHeadset(key: Int) {
        val press = Intent(Intent.ACTION_MEDIA_BUTTON).putExtra(Intent.EXTRA_KEY_EVENT, KeyEvent(KeyEvent.ACTION_DOWN, key))
        service!!.onStartCommand(press, 0, 1)
    }

    /** The queue of the phone and what was sent to other devices, once the mix plays. */
    private fun played(before: suspend (MainViewModel) -> Unit = {}, meanwhile: (MainViewModel) -> Unit) =
        lateMix(plays = true, before, meanwhile)

    /** The same after a mix that has to stay away. */
    private fun dropped(before: suspend (MainViewModel) -> Unit = {}, meanwhile: (MainViewModel) -> Unit) =
        lateMix(plays = false, before, meanwhile)

    private fun lateMix(
        plays: Boolean,
        before: suspend (MainViewModel) -> Unit,
        meanwhile: (MainViewModel) -> Unit,
    ): Late = runBlocking {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val stub = ConnectRemoteControlTest.StubCoreClient((queued + mix + "added").associateWith { sampleTrack(it, it, "Artist") })
        // Signing in opens Connect. Its first report must include the devices the listener can control.
        stub.live = reported(device("kitchen"), device("study"))
        val core = object : CoreClient by stub {
            override suspend fun loadPlaybackSession() =
                FfiPersistedPlaybackSession(queued, 1u, 32_000uL, false, "Phone", 1L)
        }
        val store = ViewModelStore()
        val preferences = testPreferences()
        SoulbeetMediaRepository.shared.reset()
        SoulbeetCoreProvider.install(core)
        val building = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        service = building.get()
        SlowServer(mix).use { server ->
            try {
                val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
                val binder = building.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
                shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
                val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
                awaitMain { !vm.uiState.value.isBooting && vm.uiState.value.playback.queueTrackIds == queued }
                player = SoulbeetMediaLibraryService::class.java.getDeclaredField("player")
                    .apply { isAccessible = true }.get(building.get()) as Player
                val hints = Bundle().apply { putBoolean("androidx.media3.session.MediaNotificationManager", true) }
                notification = connect(app, name, hints)
                widget = connect(app, name, Bundle.EMPTY)
                preferences.saveSession(server.url, StoredAuthKind.BEARER, "test", "")
                awaitMain { vm.uiState.value.config.authToken == "test" && vm.uiState.value.connectState == stub.live }
                vm.switchToLocalControl()
                awaitMain { vm.uiState.value.queueTracks.map { it.id } == queued }
                before(vm)
                vm.playMood(mood)
                awaitMain { server.asked.get() }
                val choice = vm.musicChoice()
                meanwhile(vm)
                // The press has to arrive, and what does not count shows only by the mix.
                if (plays) idleFor(150) else awaitMain { vm.musicChoice() != choice }
                server.answer()
                awaitMain { vm.vibeStudioState.value.startingMood == null }
                if (plays) {
                    awaitMain {
                        vm.uiState.value.playback.queueTrackIds == mix || stub.sentCommands.any { it.second is FfiConnectCommand.LoadQueue }
                    }
                } else {
                    idleFor(600)
                }
                Late(
                    queue = vm.uiState.value.playback.queueTrackIds,
                    sent = stub.sentCommands.map { (device, command) -> "$device ${command::class.simpleName}" },
                )
            } finally {
                notification?.release()
                widget?.release()
                store.clear()
                preferences.clearTestSession()
                building.destroy()
                SoulbeetCoreProvider.clear()
                SoulbeetMediaRepository.shared.reset()
            }
        }
    }

    @Test
    fun theMixPlaysWhenTheListenerOnlyWaited() {
        assertEquals(mix, played {}.queue)
        assertEquals(mix, played { it.seekTo(50_000L); it.cycleRepeatMode() }.queue)
    }

    @Test
    fun theMixPlaysWhenTheMusicWentOnOrPausedByItself() {
        assertEquals("Endless", mix, played { player!!.seekTo(2, C.TIME_UNSET) }.queue)
        assertEquals("a call", mix, played { player!!.pause() }.queue)
    }

    @Test
    fun aDropThatIsOverChangesNothingAnymore() {
        assertEquals(mix, played { it.removeTrackFromQueueAction("gone") }.queue)
        assertEquals(listOf("a", "b", "c"), dropped { it.removeTrackFromQueueAction("d") }.queue)
    }

    @Test
    fun aChoiceMadeOutsideTheAppCountsToo() {
        assertEquals("Next", queued, dropped { notification!!.seekToNextMediaItem() }.queue)
        assertEquals("Previous", queued, dropped { notification!!.seekToPreviousMediaItem() }.queue)
        assertEquals("notification", queued, dropped { notification!!.pause() }.queue)
        assertEquals("widget", queued, dropped { widget!!.pause() }.queue)
        assertEquals("headset", queued, dropped { pressOnHeadset(KeyEvent.KEYCODE_MEDIA_PAUSE) }.queue)
    }

    @Test
    fun aSongAddedMeanwhileStaysWithItsQueue() {
        val song = sampleTrack("added", "added", "Artist")
        assertEquals(queued + "added", dropped { it.enqueueTrackLast(song) }.queue)
        assertEquals(listOf("a", "b", "added", "c", "d"), dropped { it.enqueueTrackNext(song) }.queue)
    }

    @Test
    fun aSongChosenMeanwhileKeepsPlaying() {
        assertEquals("choose", queued, dropped { it.playQueueIndex(3) }.queue)
        assertEquals("Next", queued, dropped { it.skipNext() }.queue)
        assertEquals("Previous", queued, dropped { it.skipPrevious() }.queue)
        assertEquals("play or pause", queued, dropped { it.togglePlayPause() }.queue)
    }

    @Test
    fun aQueueChangedMeanwhileStaysAsItIs() {
        assertEquals("remove", listOf("a", "b", "c"), dropped { it.removeQueueItemAt(3) }.queue)
        assertEquals("move", listOf("a", "b", "d", "c"), dropped { it.moveQueueItem(3, 2) }.queue)
        assertEquals("clear", listOf("a", "b"), dropped { it.clearUpNext() }.queue)
        val removed: suspend (MainViewModel) -> Unit = { vm ->
            vm.removeQueueItemAt(3)
            awaitMain { vm.uiState.value.undoNotice != null }
        }
        assertEquals("undo", queued, dropped(removed) { it.undo(checkNotNull(it.uiState.value.undoNotice).key) }.queue)
    }

    @Test
    fun theMixNeverStartsInAnotherRoomThanItWasPressedFor() {
        val toKitchen = dropped { it.selectRemoteDeviceToControl("kitchen") }
        assertEquals(queued, toKitchen.queue)
        assertEquals(emptyList<String>(), toKitchen.sent)

        val toStudy = dropped(before = { it.selectRemoteDeviceToControl("kitchen") }) { it.selectRemoteDeviceToControl("study") }
        assertEquals(emptyList<String>(), toStudy.sent)

        val toPhone = dropped(before = { it.selectRemoteDeviceToControl("kitchen") }) { it.switchToLocalControl() }
        assertEquals(queued, toPhone.queue)
        assertEquals(emptyList<String>(), toPhone.sent)
    }

    @Test
    fun anotherDeviceKeepsWhatTheListenerDidOnIt() {
        val control: suspend (MainViewModel) -> Unit = { it.selectRemoteDeviceToControl("kitchen") }
        assertEquals(listOf("kitchen LoadQueue"), played(control) {}.sent)
        assertEquals(listOf("kitchen Seek", "kitchen LoadQueue"), played(control) { it.seekTo(50_000L) }.sent)
        assertEquals(listOf("kitchen TogglePlay"), dropped(control) { it.togglePlayPause() }.sent)
        assertEquals(listOf("kitchen Next"), dropped(control) { it.skipNext() }.sent)
        assertEquals(listOf("kitchen JumpToQueueIndex"), dropped(control) { it.playQueueIndex(1) }.sent)
        assertEquals(
            listOf("kitchen EnqueueLast"),
            dropped(control) { it.enqueueTrackLast(sampleTrack("added", "added", "Artist")) }.sent,
        )
    }

    @Test
    fun anotherDeviceKeepsWhatSomebodyStartedOnIt() {
        val control: suspend (MainViewModel) -> Unit = {
            it.selectRemoteDeviceToControl("kitchen")
            it.onConnectStateUpdated(reported(device("kitchen"), device("study")))
        }
        val goesOn = played(control) { it.onConnectStateUpdated(reported(device("kitchen"), device("study", listOf("other")))) }
        assertEquals(listOf("kitchen LoadQueue"), goesOn.sent)
        val started = dropped(control) { it.onConnectStateUpdated(reported(device("kitchen", listOf("other")), device("study"))) }
        assertEquals(emptyList<String>(), started.sent)
    }
}
