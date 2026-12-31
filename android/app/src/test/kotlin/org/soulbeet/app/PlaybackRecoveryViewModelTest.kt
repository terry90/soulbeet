package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.common.Player
import androidx.media3.session.MediaLibraryService
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowNetworkCapabilities
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiClipReport
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberCommand
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiRowClip
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.FailureAction
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.SkippedSong
import org.soulbeet.media.SleepTimerMode
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository
import java.net.ServerSocket
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.time.Duration
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class PlaybackRecoveryViewModelTest {
    private val repository get() = SoulbeetMediaRepository.shared
    private val notice get() = repository.playbackState.value.notice
    private val asked = AtomicInteger()
    private val unreachable = FfiException.Http("refused")
    private var source: suspend (String) -> FfiPlaybackSource = { throw FfiException.Subsonic(0L, "no") }
    private var saved = emptyList<FfiDownloadOutcome>()
    private var beforeSavedSongs: () -> Unit = {}
    private lateinit var stub: ConnectRemoteControlTest.StubCoreClient
    /** What this phone tells the others of its music, and whether it lets members at it. */
    private val told = Collections.synchronizedList(mutableListOf<Pair<FfiPlaybackSnapshot, Boolean?>>())

    @get:Rule
    val folder = TemporaryFolder()

    /** Lets player time pass until [done], for a minute at most. */
    private fun waitFor(what: String, done: () -> Boolean) =
        waitForPlayer(what, stepMs = 100L, mostMs = 60_000L, done = done)

    private fun settle() = repeat(50) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(100L))
        Thread.sleep(4L)
    }

    private fun core(ids: List<String>): CoreClient {
        stub = ConnectRemoteControlTest.StubCoreClient(ids.associateWith { sampleTrack(it, it, "Artist") })
        return object : CoreClient by stub {
            override suspend fun findClips(ask: FfiClipAsk) = clipAnswer(ask.keys)
            override suspend fun connectUpdateStateForMember(snapshot: FfiPlaybackSnapshot, volume: Boolean?) {
                told += snapshot to volume
            }
            override suspend fun loadPlaybackSession() = FfiPersistedPlaybackSession(ids, 0u, 0uL, false, null, 1L)
            override suspend fun listOfflineTracks(): List<FfiDownloadOutcome> {
                beforeSavedSongs()
                return saved
            }
            override suspend fun resolvePlaybackSourceWithOffline(
                trackId: String,
                profile: FfiAudioQualityProfile,
                offlineOnly: Boolean,
            ): FfiPlaybackSource {
                asked.incrementAndGet()
                return source(trackId)
            }
        }
    }

    private fun wav(seconds: Int): ByteArray {
        val size = 8_000 * 2 * seconds
        return ByteBuffer.allocate(44 + size).order(ByteOrder.LITTLE_ENDIAN)
            .put("RIFF".toByteArray()).putInt(36 + size).put("WAVEfmt ".toByteArray())
            .putInt(16).putShort(1).putShort(1).putInt(8_000).putInt(16_000).putShort(2).putShort(16)
            .put("data".toByteArray()).putInt(size).array()
    }

    private fun savedFile(id: String, bytes: ByteArray): FfiPlaybackSource {
        val file = folder.newFile().apply { writeBytes(bytes) }
        saved += FfiDownloadOutcome(id, file.path, "wav", null, file.length().toULong(), true, null, 0L, 0L)
        return FfiPlaybackSource.LocalFile(file.path, "wav", null)
    }

    private fun withPausedSong(vararg ids: String = arrayOf("first", "second"), check: (MainViewModel) -> Unit) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val manager = app.getSystemService(ConnectivityManager::class.java)
        val online = ShadowNetworkCapabilities.newInstance()
        shadowOf(online).addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        shadowOf(manager).setNetworkCapabilities(manager.activeNetwork, online)
        val store = ViewModelStore()
        repository.reset()
        SoulbeetCoreProvider.install(core(ids.toList()))
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            waitFor("the saved song") {
                !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == "first"
            }
            check(vm)
        } finally {
            store.clear()
            service.destroy()
            SoulbeetCoreProvider.clear()
            repository.reset()
        }
    }

    /** The player of the test runs through a song in no time, and could be done with it between two looks. */
    private fun MainViewModel.repeatSong() = waitFor("the same song over and over") {
        (uiState.value.repeatMode == Player.REPEAT_MODE_ONE).also { if (!it) cycleRepeatMode() }
    }

    private fun MainViewModel.fail(cause: PlaybackFailure) {
        repository.setNotice(PlaybackNotice.Failed(cause))
        waitFor("the message") { uiState.value.playback.notice == PlaybackNotice.Failed(cause) }
    }

    @Test
    fun memberCommandsNeedFreshLocalMedia3Playback() = withPausedSong { vm ->
        val song = savedFile("first", wav(180))
        source = { song }
        val bridge = MediaControllerBridge(ApplicationProvider.getApplicationContext())
        val volumes = mutableListOf<Float>()
        fun press(state: MediaPlaybackUiState, action: FfiMemberAction) =
            bridge.controlByMember(state, action) { volumes.add(it) }
        try {
            bridge.onMusicChosen = { error("A member cannot supersede the owner's queue") }
            assertFalse(press(repository.playbackState.value, FfiMemberAction.Play))
            bridge.connect()
            waitFor("controller") { bridge.isConnected.value }
            vm.togglePlayPause()
            val volume = FfiMemberAction.Volume(0.35f)
            // Robolectric drains the WAV almost immediately, so press as soon as both the
            // service and its controller report the same song playing.
            waitForPlayer("volume available while the song plays", stepMs = 5, mostMs = 30_000) {
                val here = repository.playbackState.value
                here.currentTrackId == "first" && here.isPlaying && press(here, volume)
            }
            val playing = repository.playbackState.value
            assertFalse(press(playing.copy(currentTrackId = "second"), volume))
            assertFalse(press(playing.copy(currentIndex = 1), volume))
            assertTrue(press(playing, FfiMemberAction.Pause))
            waitForPlayer("pause", stepMs = 5, mostMs = 30_000) {
                repository.playbackState.value.run { !isPlaying && !playWhenReady }
            }
            assertFalse(press(playing, volume))
            assertEquals(listOf(0.35f), volumes)
            // Media3 can still be buffering when it acknowledges a pause.
            waitForPlayer("ready to resume", stepMs = 5, mostMs = 30_000) {
                val here = repository.playbackState.value
                !here.isBuffering && !here.playWhenReady && press(here, FfiMemberAction.Play)
            }
            waitForPlayer("the same song again", stepMs = 5, mostMs = 30_000) {
                repository.playbackState.value.run { isPlaying && currentTrackId == "first" }
            }
        } finally {
            bridge.release()
        }
    }

    @Test
    fun retryStartsOneAttemptHoweverOftenItIsPressed() {
        /** The requests of a whole attempt that was asked for with [presses]. */
        fun requests(presses: Int): Int {
            asked.set(0)
            withPausedSong { vm ->
                vm.recoverPlayback(FailureAction.RETRY)
                settle()
                assertEquals("nothing to try again", 0, asked.get())
                vm.fail(PlaybackFailure.LOAD)
                vm.recoverPlayback(FailureAction.RETRY)
                waitFor("the attempt") { notice == PlaybackNotice.Retrying }
                repeat(presses - 1) { vm.recoverPlayback(FailureAction.RETRY) }
                assertTrue("still the same attempt", vm.uiState.value.playback.playWhenReady)
                waitFor("its end") { vm.uiState.value.playback.notice == PlaybackNotice.Failed(PlaybackFailure.LOAD) }
                settle()
                assertEquals("first", vm.uiState.value.playback.currentTrackId)
                assertFalse(vm.uiState.value.playback.playWhenReady)
            }
            return asked.get()
        }
        val once = requests(presses = 1)
        assertTrue(once > 0)
        assertEquals(once, requests(presses = 4))
    }

    @Test
    fun aPauseEndsTheListenersOwnAttempt() = withPausedSong { vm ->
        val answer = CountDownLatch(1)
        val song = savedFile("first", wav(40))
        vm.fail(PlaybackFailure.SERVER)
        source = { answer.await(20, TimeUnit.SECONDS); song }
        vm.recoverPlayback(FailureAction.RETRY)
        waitFor("the attempt") { notice == PlaybackNotice.Retrying && asked.get() > 0 }
        vm.togglePlayPause()
        waitFor("the pause") { !repository.playbackState.value.playWhenReady }
        answer.countDown()
        settle()
        assertNull(notice)
        assertFalse(repository.playbackState.value.isPlaying)
    }

    @Test
    fun aChangedQueueLeavesTheWaitingAttemptAlone() {
        val changes = mapOf<String, (MainViewModel, MediaControllerBridge) -> Unit>(
            "another song removed" to { vm, _ -> vm.removeQueueItemAt(2) },
            "the rest replaced" to { _, car -> car.replaceUpcoming(listOf(sampleTrack("second", "second", "Artist"))) },
        )
        for ((name, change) in changes) {
            source = { throw unreachable }
            asked.set(0)
            withPausedSong("first", "second", "third") { vm ->
                val car = MediaControllerBridge(ApplicationProvider.getApplicationContext())
                car.connect()
                settle()
                vm.togglePlayPause()
                waitFor("$name: trying") { notice == PlaybackNotice.Trying }
                val before = asked.get()
                change(vm, car)
                waitFor("$name: its end") { notice == PlaybackNotice.Failed(PlaybackFailure.SERVER) }
                assertTrue("$name: asked again", asked.get() > before)
                assertEquals("first", vm.uiState.value.playback.currentTrackId)
                assertEquals(2, vm.uiState.value.playback.queueTrackIds.size)
                car.release()
            }
        }
    }

    @Test
    fun aRefusedRadioOrChoiceLeavesNoAttemptBehind() {
        val choices = mapOf<String, (MainViewModel, MediaControllerBridge) -> Unit>(
            "radio" to { vm, _ -> vm.startTrackRadio() },
            "another playlist" to { _, car -> car.playContainer("playlist:gone", "Another playlist") },
        )
        for ((name, choose) in choices) {
            source = { throw unreachable }
            asked.set(0)
            withPausedSong("first", "second", "third") { vm ->
                val car = MediaControllerBridge(ApplicationProvider.getApplicationContext())
                car.connect()
                settle()
                vm.playUntil("$name: trying") { it == PlaybackNotice.Trying }
                val before = asked.get()
                choose(vm, car)
                waitFor("$name: its end") { notice == PlaybackNotice.Failed(PlaybackFailure.SERVER) }
                assertTrue("$name: asked again", asked.get() > before)
                assertFalse("$name: one press plays", repository.playbackState.value.playWhenReady)
                assertEquals(listOf("first", "second", "third"), vm.uiState.value.playback.queueTrackIds)
                car.release()
            }
        }
    }

    @Test
    fun aQueueChangedWhileASavedSongIsLookedForStillEndsInAReason() = withPausedSong("first", "second", "third") { vm ->
        source = { throw unreachable }
        vm.togglePlayPause()
        waitFor("trying") { notice == PlaybackNotice.Trying }
        val looking = CountDownLatch(1)
        val changed = CountDownLatch(1)
        beforeSavedSongs = { looking.countDown(); changed.await(20, TimeUnit.SECONDS) }
        waitFor("the look for a saved song") { looking.count == 0L }
        vm.removeQueueItemAt(2)
        waitFor("the change") { repository.playbackState.value.queueTrackIds.size == 2 }
        changed.countDown()
        waitFor("its end") { notice == PlaybackNotice.Failed(PlaybackFailure.SERVER) }
    }

    @Test
    fun removingTheSongThatWaitsStartsTheNextOne() = withPausedSong("first", "second", "third") { vm ->
        val song = savedFile("second", wav(40))
        source = { id -> if (id == "first") throw unreachable else song }
        vm.repeatSong()
        vm.togglePlayPause()
        waitFor("trying") { notice == PlaybackNotice.Trying }
        vm.removeQueueItemAt(0)
        waitFor("the next song") { repository.playbackState.value.run { isPlaying && currentTrackId == "second" } }
        // Without the removal the player would get there too, once it gave up on the first song.
        assertEquals(listOf("second", "third"), repository.playbackState.value.queueTrackIds)
        assertNull(notice)
    }

    /** The results have a preview for the song `a`. */
    private fun MainViewModel.phoneWithPreview(): FakeClipPhone {
        val phone = FakeClipPhone()
        clipSound = { phone }
        clips.show(MUSIC_RESULTS)
        clips.list(MUSIC_RESULTS, "tidal", true, setOf("a"))
        clips.see(MUSIC_RESULTS, listOf("a"))
        waitFor("the answer") { clips.ui.value.rows[MUSIC_RESULTS]?.get("a")?.state == FfiRowClip.READY }
        return phone
    }

    private fun music() = repository.playbackState.value
    private fun plays() = music().run { isPlaying && !isBuffering }

    /** This phone is the player of its account, and a member may control it. What it gives is what the member presses. */
    private fun MainViewModel.sharedWithMember(): (FfiMemberAction) -> Unit {
        val here = remoteSnapshot(listOf("first"), pending = false)
        val phone = FfiConnectDevice("phone", "Phone", FfiDevicePlatform.ANDROID, true, 1L, here)
        updateUiStateForTest { it.copy(config = it.config.copy(deviceId = "phone")) }
        connectController.launchConnectWsDial(checkNotNull(SoulbeetCoreProvider.getOrNull()), uiState.value.config)
        val room = checkNotNull(stub.capturedEventListener)
        room.onConnectStateChanged(FfiConnectState(true, listOf(phone), "phone", mapOf("phone" to here)))
        repeatSong()
        return { action ->
            room.onConnectEvent(FfiConnectEvent.MemberCommand(FfiMemberCommand("first", 0uL, music().isPlaying, action)))
            shadowOf(Looper.getMainLooper()).idle()
        }
    }

    @Test
    fun aPauseOfAMemberStaysWhenAPreviewIsOnItsWay() = withPausedSong { vm ->
        val song = savedFile("first", wav(300))
        source = { song }
        vm.phoneWithPreview()
        val press = vm.sharedWithMember()
        vm.togglePlayPause()
        waitForPlayer("the pause", stepMs = 5, mostMs = 30_000) {
            if (plays()) {
                if (vm.clips.ui.value.live == null) vm.clips.tap(MUSIC_RESULTS, "a")
                press(FfiMemberAction.Pause)
            }
            !music().playWhenReady
        }
        assertNull(vm.clips.ui.value.live)
        settle()
        assertFalse(music().playWhenReady)
    }

    @Test
    fun aMemberNeverPlaysTheMusicOverAPreview() = withPausedSong { vm ->
        val song = savedFile("first", wav(300))
        source = { song }
        val phone = vm.phoneWithPreview()
        val press = vm.sharedWithMember()
        vm.togglePlayPause()
        waitForPlayer("music", stepMs = 5, mostMs = 30_000, done = ::plays)
        vm.clips.tap(MUSIC_RESULTS, "a")
        told.clear()
        phone.says(1, FfiClipReport.READY, FfiClipReport.SOUNDING)
        fun pressPlay() {
            press(FfiMemberAction.Play)
            press(FfiMemberAction.Seek(5_000uL))
        }
        // Paused, the player of the test soon swallows all it may load, and then takes no press at all.
        assertTrue("silent and ready", music().run { !isPlaying && !isBuffering })
        pressPlay()
        waitForPlayer("what the others hear of the silence", stepMs = 5, mostMs = 30_000) { told.lastOrNull()?.first?.isPlaying == false }
        assertEquals("the preview is nobody else's business", setOf("first"), told.map { it.first.songId }.toSet())
        assertEquals("the music waits for the preview alone", setOf(null), told.map { it.second }.toSet())
        pressPlay()
        settle()
        assertFalse(music().playWhenReady)
        assertEquals("a", vm.clips.ui.value.live?.key)
        phone.says(1, FfiClipReport.ENDED)
        waitFor("the music goes on") { music().playWhenReady }
    }

    @Test
    fun aPreviewPausesTheMusicWhereItIsAndNothingElseOfItChanges() = withPausedSong { vm ->
        val song = savedFile("first", wav(300))
        source = { song }
        val phone = vm.phoneWithPreview()
        fun sounds(attempt: Int) {
            vm.clips.tap(MUSIC_RESULTS, "a")
            assertTrue("the music goes on until the preview is ready", music().playWhenReady)
            phone.says(attempt, FfiClipReport.READY, FfiClipReport.SOUNDING)
            waitFor("silence") { !music().isPlaying && !music().playWhenReady }
        }
        vm.togglePlayPause()
        waitFor("music") { music().isPlaying && vm.playbackPositionMs.value > 1_000L }
        val queue = music().queueTrackIds

        sounds(1)
        val place = vm.playbackPositionMs.value
        val web = remoteSnapshot(listOf("pc"), pending = false)
        val other = FfiConnectDevice("web", "PC", FfiDevicePlatform.WEB, true, 1L, web)
        val online = FfiConnectState(true, listOf(other), other.deviceId, mapOf(other.deviceId to web))
        vm.updateUiStateForTest { it.copy(config = it.config.copy(deviceId = "phone", followPlayingDevice = true)) }
        vm.onConnectStateUpdated(online)
        assertNull("a pause for a preview hands the music to nobody", vm.uiState.value.controlledDeviceId)
        vm.onConnectStateUpdated(FfiConnectState(true, emptyList(), null, emptyMap()))
        phone.says(1, FfiClipReport.ENDED)
        assertTrue("from the same place", vm.playbackPositionMs.value - place in 0L..1_000L)
        waitFor("the music again") { music().isPlaying }
        assertEquals("first" to queue, music().currentTrackId to music().queueTrackIds)

        sounds(2)
        vm.seekTo(200_000L)
        waitFor("another place") { vm.playbackPositionMs.value == 200_000L }
        assertEquals("stop 2", phone.told.last())
        assertNull(vm.clips.ui.value.live)
        settle()
        assertFalse("somebody moved it meanwhile", music().playWhenReady)

        vm.togglePlayPause()
        waitFor("music") { music().isPlaying }
        sounds(3)
        vm.togglePlayPause()
        waitFor("the listener's own play") { music().isPlaying }
        assertEquals("stop 3", phone.told.last())
        assertEquals("first" to queue, music().currentTrackId to music().queueTrackIds)
        vm.togglePlayPause()
        waitFor("the listener's own pause") { !music().playWhenReady }
        vm.onConnectStateUpdated(online)
        assertEquals("a pause of the listener does", "web", vm.uiState.value.controlledDeviceId)
    }

    /** Like the original file of a music server: ranges work, a time in the address does not. */
    private fun serveOriginal(song: ByteArray, requests: MutableList<String>): ServerSocket {
        val server = ServerSocket(0)
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val socket = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    runCatching {
                        socket.use {
                            val lines = it.getInputStream().bufferedReader().lineSequence().takeWhile(String::isNotEmpty).toList()
                            val range = lines.firstOrNull { line -> line.startsWith("Range", ignoreCase = true) }
                            requests += "${"timeOffset" in lines[0]} ${range?.substringAfter("bytes=")}"
                            val from = range?.substringAfter("bytes=")?.substringBefore('-')?.toInt() ?: 0
                            val status = if (range == null) "200 OK" else "206 Partial Content"
                            it.getOutputStream().write(
                                ("HTTP/1.1 $status\r\nContent-Type: audio/wav\r\nAccept-Ranges: bytes\r\n" +
                                    "Content-Range: bytes $from-${song.size - 1}/${song.size}\r\n" +
                                    "Content-Length: ${song.size - from}\r\nConnection: close\r\n\r\n").toByteArray(),
                            )
                            // From the start the rest only trickles in, so a later place is never
                            // there before the player asks for it.
                            val soon = if (range == null) 32_000 else song.size - from
                            it.getOutputStream().write(song, from, soon)
                            for (at in from + soon until song.size step 1_000) {
                                Thread.sleep(50L)
                                it.getOutputStream().write(song, at, minOf(1_000, song.size - at))
                            }
                        }
                    }
                }
            }
        }
        return server
    }

    private fun MainViewModel.playUntil(what: String, reached: (PlaybackNotice?) -> Boolean) {
        togglePlayPause()
        waitFor(what) { reached(notice) }
    }

    /** [lose] ends with a song that has no source. It is moved to 1:00 and then started with [start]. */
    private fun aNewPlaceIsAskedFor(
        lose: (MainViewModel) -> Unit,
        waits: Boolean = true,
        afterwards: () -> Unit = {},
        start: (MainViewModel) -> Unit = {},
    ) {
        val requests = Collections.synchronizedList(mutableListOf<String>())
        val server = serveOriginal(wav(180), requests)
        withPausedSong { vm ->
            lose(vm)
            val before = asked.get()
            vm.seekTo(60_000L)
            if (waits) {
                settle()
                assertEquals("nothing is asked before the next start", before, asked.get())
                assertEquals(60_000L, vm.playbackPositionMs.value)
            }
            afterwards()
            source = { FfiPlaybackSource.StreamUrl("http://127.0.0.1:${server.localPort}/stream", "wav", null, emptyList()) }
            start(vm)
            // The song is over in a moment here, so its place is read as soon as it plays.
            val shown = mutableListOf<Long>()
            waitFor("the song") {
                if (repository.playbackState.value.currentTrackId == "first") shown += vm.playbackPositionMs.value
                repository.playbackState.value.isPlaying
            }
            settle()
            assertTrue("the place in the file: $requests", "false ${44 + 60 * 16_000}-" in requests)
            assertTrue("no time in the address: $requests", requests.none { it.startsWith("true") })
            assertTrue("the place on the screen: $shown $requests", shown.last() >= 60_000L)
        }
        server.close()
    }

    @Test
    fun aNewPlaceOnAFailedSongWaitsForRetry() = aNewPlaceIsAskedFor(
        lose = { vm ->
            source = { throw unreachable }
            vm.playUntil("the failure") { it is PlaybackNotice.Failed }
        },
        start = { vm -> vm.recoverPlayback(FailureAction.RETRY) },
    )

    @Test
    fun aNewPlaceOnASongPausedDuringAnAttemptWaitsForPlay() = aNewPlaceIsAskedFor(
        lose = { vm ->
            source = { throw unreachable }
            vm.playUntil("trying") { it == PlaybackNotice.Trying }
            vm.playUntil("the pause") { it == null }
        },
        start = { vm -> vm.togglePlayPause() },
    )

    @Test
    fun aNewPlaceOnASongWhoseReasonIsGoneWaitsForPlay() = aNewPlaceIsAskedFor(
        lose = { vm ->
            source = { throw FfiException.NotConfigured("navidrome credentials") }
            vm.playUntil("the failure") { it == PlaybackNotice.Failed(PlaybackFailure.NO_SERVER) }
            SoulbeetCoreProvider.install(core(listOf("first", "second")))
            waitFor("an ordinary song") { notice == null }
            settle()
        },
        start = { vm -> vm.togglePlayPause() },
    )

    @Test
    fun aNewPlaceDuringAnAttemptOutlivesItsFailure() = aNewPlaceIsAskedFor(
        lose = { vm ->
            source = { throw unreachable }
            vm.playUntil("trying") { it == PlaybackNotice.Trying }
        },
        waits = false,
        afterwards = { waitFor("the failure") { notice is PlaybackNotice.Failed } },
        start = { vm -> vm.recoverPlayback(FailureAction.RETRY) },
    )

    @Test
    fun aNewPlaceOnASongThatIsLoadingOutlivesItsFailure() {
        val answer = CountDownLatch(1)
        aNewPlaceIsAskedFor(
            lose = { vm ->
                source = { answer.await(20, TimeUnit.SECONDS); throw unreachable }
                vm.playUntil("the request") { asked.get() > 0 }
            },
            waits = false,
            afterwards = {
                settle()
                answer.countDown()
                waitFor("the failure") { notice is PlaybackNotice.Failed }
            },
            start = { vm -> vm.recoverPlayback(FailureAction.RETRY) },
        )
    }

    @Test
    fun aSleepTimerThatEndsDuringAnAttemptStopsTheMusic() = withPausedSong { vm ->
        val answer = CountDownLatch(1)
        val song = savedFile("first", wav(40))
        source = { throw unreachable }
        vm.togglePlayPause()
        waitFor("trying") { notice == PlaybackNotice.Trying }
        source = { answer.await(60, TimeUnit.SECONDS); song }
        vm.setSleepTimerMinutes(1)
        waitFor("the timer") { repository.playbackState.value.sleepTimer.mode == SleepTimerMode.DURATION }
        repeat(700) {
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(100L))
        }
        assertEquals(SleepTimerMode.OFF, repository.playbackState.value.sleepTimer.mode)
        answer.countDown()
        settle()
        assertFalse(repository.playbackState.value.playWhenReady)
        assertNull(notice)
    }

    @Test
    fun aConnectedServerMakesItAnOrdinaryPausedSong() = withPausedSong { vm ->
        vm.fail(PlaybackFailure.NO_SERVER)
        SoulbeetCoreProvider.install(core(listOf("first", "second")))
        waitFor("an ordinary song") { vm.uiState.value.playback.notice == null }
        assertEquals("first", vm.uiState.value.playback.currentTrackId)
        assertFalse(repository.playbackState.value.playWhenReady)
        assertEquals("only Play starts it", 0, asked.get())

        vm.fail(PlaybackFailure.LOAD)
        SoulbeetCoreProvider.install(core(listOf("first", "second")))
        settle()
        assertEquals("another cause stays", PlaybackNotice.Failed(PlaybackFailure.LOAD), notice)
    }

    /** The setting outlives a test, so it is switched off again. */
    private fun withOfflineOnly(vararg ids: String = arrayOf("first", "second"), check: (MainViewModel) -> Unit) =
        withPausedSong(*ids) { vm ->
            vm.setOfflineOnly(true)
            waitFor("Offline Only") { repository.playbackState.value.offlineOnly && vm.uiState.value.config.offlineOnly }
            try {
                check(vm)
            } finally {
                if (vm.uiState.value.config.offlineOnly) vm.setOfflineOnly(false)
                waitFor("online again") { !repository.playbackState.value.offlineOnly }
            }
        }

    @Test
    fun offlineOnlySwitchedOffElsewhereTakesItsReasonAway() = withOfflineOnly { vm ->
        vm.fail(PlaybackFailure.OFFLINE_ONLY)
        vm.setOfflineOnly(false)
        waitFor("an ordinary song") { vm.uiState.value.playback.notice == null }
        settle()
        assertFalse(repository.playbackState.value.playWhenReady)
        assertEquals("only Play starts it", 0, asked.get())
    }

    @Test
    fun aBrokenSavedSongIsNotCalledUnsaved() = withOfflineOnly { vm ->
        val files = mapOf("first" to savedFile("first", "broken".toByteArray()), "second" to savedFile("second", wav(40)))
        source = { id -> files.getValue(id) }
        vm.repeatSong()
        vm.togglePlayPause()
        waitFor("the notice") { vm.uiState.value.notice?.message?.contains("first") == true }
        assertEquals("Couldn't play first. Playing a saved song.", vm.uiState.value.notice?.message)
        waitFor("the next song") { repository.playbackState.value.run { isPlaying && currentTrackId == "second" } }
    }

    @Test
    fun goingOnlinePlaysTheSongThatWaited() = withOfflineOnly { vm ->
        vm.fail(PlaybackFailure.OFFLINE_ONLY)
        vm.recoverPlayback(FailureAction.GO_ONLINE)
        waitFor("the song") { asked.get() > 0 }
        assertFalse(vm.uiState.value.config.offlineOnly)
        assertFalse(repository.playbackState.value.offlineOnly)
    }

    @Test
    fun aServerThatWasConnectedElsewhereIsFoundWithOnePress() = withPausedSong { vm ->
        vm.fail(PlaybackFailure.NO_SERVER)
        assertEquals(FailureAction.RETRY, PlaybackFailure.NO_SERVER.action)
        vm.recoverPlayback(FailureAction.RETRY)
        waitFor("the song") { asked.get() > 0 }
        assertFalse("nothing in Settings helps", vm.uiState.value.showSettingsSheet)
    }

    @Test
    fun anotherDeviceCanPauseASongThatIsTriedAgain() {
        for ((notice, playing) in mapOf(
            PlaybackNotice.Trying to true,
            PlaybackNotice.Retrying to true,
            PlaybackNotice.Failed(PlaybackFailure.LOAD) to false,
        )) {
            val song = MediaPlaybackUiState(currentTrackId = "first", queueTrackIds = listOf("first"), notice = notice)
            val shown = buildPlaybackSnapshotFromState(song, 0L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF)
            assertEquals("$notice", playing, shown.isPlaying)
        }
    }

    @Test
    fun aSongLeftForASavedOneIsNamed() = withPausedSong { vm ->
        repository.reportSkippedToSaved(SkippedSong("Night Drive"))
        waitFor("the notice") { vm.uiState.value.notice != null }
        assertEquals("Night Drive isn't saved here. Playing a saved song.", vm.uiState.value.notice?.message)
    }
}
