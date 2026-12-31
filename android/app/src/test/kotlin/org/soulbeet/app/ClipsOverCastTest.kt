package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Handler
import android.os.Looper
import androidx.annotation.OptIn
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaLibraryService
import androidx.test.core.app.ApplicationProvider
import java.lang.reflect.InvocationTargetException
import java.lang.reflect.Modifier
import java.lang.reflect.Proxy
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.time.Duration
import java.util.Collections
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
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
import org.robolectric.util.ReflectionHelpers
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiClipReport.ENDED
import org.soulbeet.core.FfiClipReport.FAILED
import org.soulbeet.core.FfiClipReport.INTERRUPTED
import org.soulbeet.core.FfiClipReport.READY
import org.soulbeet.core.FfiClipReport.SOUNDING
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectEvent
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiMemberCommand
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiRowClip
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.CastLibrary
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** A preview on the phone while its music plays on a speaker of Google Cast. */
@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = ClipsOverCastTest.Library::class)
class ClipsOverCastTest {
    class Library : Application(), CastLibrary {
        val announced = mutableListOf<String>()
        /** A song has its link once this is done. */
        var links = CompletableDeferred(Unit)
        override suspend fun castUrl(core: CoreClient, song: String, raw: Boolean) = "test".also { links.await() }
        override suspend fun announceCast(core: CoreClient, song: String, playId: String) = announced.add(song)
    }

    /** What Google Cast does with the player. The types of a speaker belong to the media module alone. */
    private class Speaker(private val service: SoulbeetMediaLibraryService) {
        val told = mutableListOf<String>()
        var place = 0L
            private set
        private var load = ""
        private val type = Class.forName("org.soulbeet.media.Receiver")
        private val receiver = Proxy.newProxyInstance(type.classLoader, arrayOf(type)) { _, method, args ->
            when (method.name) {
                "getVolume" -> 0.5f
                "getMuted" -> false
                "load" -> {
                    load = args[0] as String
                    place = args[3] as Long
                    told += "load ${AutoBrowseTree.resolveTrackId(args[2] as MediaItem)} ${args[4]}"
                }
                "play" -> told += if (args[0] == true) "play" else "pause"
                else -> told += method.name
            }.takeUnless { method.returnType == Void.TYPE }
        }
        private val player: Any get() = ReflectionHelpers.getField(service, "player")
        val phone: Player get() = ReflectionHelpers.getField(service, "local")

        private fun Any.call(name: String, vararg args: Any?) {
            val method = javaClass.declaredMethods.single {
                it.name.substringBefore('$') == name && !Modifier.isStatic(it.modifiers) && it.parameterCount == args.size
            }
            method.isAccessible = true
            try {
                method.invoke(this, *args)
            } catch (e: InvocationTargetException) {
                throw e.targetException
            }
        }

        fun join() {
            SoulbeetMediaRepository.shared.call("updateCast", true, "Kitchen", 0.5f, false)
            service.call("startCast", receiver)
        }

        fun leave() {
            service.call("stopCast")
            SoulbeetMediaRepository.shared.call("updateCast", true, null, 0f, false)
        }

        fun loseConnection() = player.call("suspendOutput")
        fun findConnection() = player.call("resumeOutput")

        fun says(state: String, at: Long) {
            val states = Class.forName("org.soulbeet.media.ReceiverState").enumConstants!!
            player.call("received", load, states.single { it.toString() == state }, at)
        }
    }

    @get:Rule val folder = TemporaryFolder()

    private val app = ApplicationProvider.getApplicationContext<Library>()
    private val repository get() = SoulbeetMediaRepository.shared
    private val music get() = repository.playbackState.value
    private val songs = listOf("first", "second")
    private val stub = ConnectRemoteControlTest.StubCoreClient(songs.associateWith { sampleTrack(it, it, "Artist") })
    /** What this phone tells the others of its music, and whether it lets members at it. */
    private val shown = Collections.synchronizedList(mutableListOf<Pair<FfiPlaybackSnapshot, Boolean?>>())
    private val clip = FakeClipPhone()
    private lateinit var vm: MainViewModel
    private lateinit var speaker: Speaker
    private var phoneStarts = 0

    private fun waitFor(what: String, done: () -> Boolean) = waitForPlayer(what, stepMs = 5L, mostMs = 20_000L, done = done)

    private fun settle(time: Duration = Duration.ofSeconds(3)) = repeat(30) {
        shadowOf(Looper.getMainLooper()).idleFor(time.dividedBy(30))
        Thread.sleep(3L)
    }

    /** Long enough for the messages between the app and its player. */
    private fun moment() = settle(Duration.ofMillis(100))

    private fun silence(seconds: Int): String {
        val size = 16_000 * seconds
        val wav = ByteBuffer.allocate(44 + size).order(ByteOrder.LITTLE_ENDIAN)
            .put("RIFF".toByteArray()).putInt(36 + size).put("WAVEfmt ".toByteArray())
            .putInt(16).putShort(1).putShort(1).putInt(8_000).putInt(16_000).putShort(2).putShort(16)
            .put("data".toByteArray()).putInt(size).array()
        return folder.newFile().apply { writeBytes(wav) }.path
    }

    /** The queue of the phone waits, and the results have a preview. */
    private fun onAPhone(check: () -> Unit) {
        val song = silence(300)
        val core = object : CoreClient by stub {
            override suspend fun findClips(ask: FfiClipAsk) = clipAnswer(ask.keys)
            override suspend fun loadPlaybackSession() = FfiPersistedPlaybackSession(songs, 0u, 0uL, false, null, 1L)
            override suspend fun connectUpdateStateForMember(snapshot: FfiPlaybackSnapshot, volume: Boolean?) {
                shown += snapshot to volume
            }
            override suspend fun resolvePlaybackSourceWithOffline(
                trackId: String, profile: FfiAudioQualityProfile, offlineOnly: Boolean,
            ) = FfiPlaybackSource.LocalFile(song, "wav", null)
        }
        val store = ViewModelStore()
        repository.reset()
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        val castEnds = CoroutineScope(Dispatchers.Main.immediate)
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            waitFor("the saved song") { !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == "first" }
            speaker = Speaker(service.get())
            speaker.phone.addListener(object : Player.Listener {
                override fun onPlayWhenReadyChanged(playWhenReady: Boolean, reason: Int) {
                    if (playWhenReady) phoneStarts++
                }
            })
            vm.clipSound = { clip }
            vm.clips.show(MUSIC_RESULTS)
            vm.clips.list(MUSIC_RESULTS, "tidal", true, setOf("a"))
            vm.clips.see(MUSIC_RESULTS, listOf("a"))
            waitFor("the answer") { vm.clips.ui.value.rows[MUSIC_RESULTS]?.get("a")?.state == FfiRowClip.READY }
            // As the service does with a real speaker. The app is there before it.
            castEnds.launch {
                repository.playbackState.map { it.offlineOnly || it.isRemoteControlling }.distinctUntilChanged()
                    .collect { if (it && music.castName != null) speaker.leave() }
            }
            check()
        } finally {
            castEnds.cancel()
            store.clear()
            service.destroy()
            SoulbeetCoreProvider.clear()
            repository.reset()
        }
    }

    /** The music plays on the speaker, half a minute into the song. */
    private fun onASpeaker(check: () -> Unit) = onAPhone {
        speaker.join()
        vm.togglePlayPause()
        waitFor("the song on the speaker") { speaker.told.isNotEmpty() && music.playWhenReady }
        speaker.says("PLAYING", 30_000)
        waitFor("music") { music.isPlaying }
        moment()
        phoneStarts = 0
        speaker.told.clear()
        check()
    }

    private fun tap() {
        vm.clips.tap(MUSIC_RESULTS, "a")
        assertEquals("a", vm.clips.ui.value.live?.key)
    }

    private fun sounds() {
        tap()
        clip.says(clip.addresses.size, READY, SOUNDING)
        waitFor("a pause of the music") { !music.playWhenReady }
        moment()
    }

    /** The music waits, on this phone or elsewhere, and goes on for nobody but the listener. */
    private fun assertWaits(at: Long) {
        assertNull("the preview is over", vm.clips.ui.value.live)
        settle(Duration.ofSeconds(40))
        assertFalse(music.playWhenReady)
        assertEquals("the phone stays silent", 0, phoneStarts)
        assertEquals("first", music.currentTrackId)
        assertEquals(at.toDouble(), vm.playbackPositionMs.value.toDouble(), 1_000.0)
    }

    @Test
    fun theSpeakerWaitsForAPreviewAndGoesOnWithTheSameSong() = onASpeaker {
        settle()
        assertEquals(listOf("first"), app.announced)
        val play = music.activePlay?.playId
        val queue = music.queueTrackIds
        tap()
        settle(Duration.ofMillis(300))
        assertTrue("the music plays until the preview is ready", music.isPlaying)
        assertEquals(emptyList<String>(), speaker.told)
        clip.says(1, READY, SOUNDING)
        waitFor("the pause") { speaker.told == listOf("pause") }
        speaker.says("PAUSED", 34_000)
        settle()
        assertEquals("a", vm.clips.ui.value.live?.key)

        clip.says(1, ENDED)
        waitFor("the music again") { speaker.told == listOf("pause", "play") }
        speaker.says("PLAYING", 34_000)
        waitFor("music") { music.isPlaying }
        settle()
        assertEquals("no new play and no second announcement", play to listOf("first"), music.activePlay?.playId to app.announced)
        assertEquals("first" to queue, music.currentTrackId to music.queueTrackIds)
        assertEquals(0, phoneStarts)
    }

    @Test
    fun theSpeakerHearsNothingOfAPreviewThatNeverStarts() = onASpeaker {
        tap()
        settle(Duration.ofMillis(1_600))
        assertNull(vm.clips.ui.value.live)
        assertFalse("too late", clip.says(1, READY))
        settle()
        assertEquals(emptyList<String>(), speaker.told)
        assertTrue(music.isPlaying)
    }

    @Test
    fun aSongThatRunsOutUnderAPreviewIsFollowedByTheNext() = onASpeaker {
        sounds()
        speaker.says("FINISHED", 0)
        settle()
        assertEquals("first", music.currentTrackId)
        clip.says(1, ENDED)
        waitFor("the next song") { speaker.told == listOf("pause", "load second true") }
        speaker.says("PLAYING", 0)
        waitFor("music") { music.isPlaying && music.currentTrackId == "second" }
        assertEquals(0, phoneStarts)
    }

    @Test
    fun aLinkThatRunsOutUnderAPreviewIsAskedForAgainAtTheSamePlace() = onASpeaker {
        settle(Duration.ofMinutes(25).minusSeconds(10))
        speaker.says("PLAYING", 40_000)
        moment()
        val play = music.activePlay?.playId
        sounds()
        speaker.says("PAUSED", 41_000)
        settle(Duration.ofSeconds(20))
        clip.says(1, ENDED)
        waitFor("a new link") { speaker.told.lastOrNull() == "load first true" }
        assertEquals(41_000L, speaker.place)
        speaker.says("PLAYING", 41_000)
        waitFor("music") { music.isPlaying }
        assertEquals("no new play", play, music.activePlay?.playId)
        assertEquals(0, phoneStarts)
    }

    @Test
    fun aSpeakerThatLeavesDuringAPreviewNeverStartsThePhone() = onASpeaker {
        sounds()
        speaker.says("PAUSED", 34_000)
        speaker.leave()
        moment()
        clip.says(1, ENDED)
        assertWaits(34_000)
    }

    @Test
    fun aSpeakerThatLeavesWhileAPreviewLoadsNeverStartsThePhone() = onASpeaker {
        tap()
        speaker.leave()
        moment()
        clip.says(1, READY, SOUNDING)
        clip.says(1, ENDED)
        assertWaits(30_000)
    }

    @Test
    fun aSpeakerChosenDuringAPreviewGetsTheMusicThatWaits() = onAPhone {
        vm.togglePlayPause()
        waitFor("music") { music.isPlaying }
        sounds()
        phoneStarts = 0
        app.links = CompletableDeferred()
        speaker.join()
        waitFor("the music goes on") { music.playWhenReady }
        assertEquals("stop 1", clip.told.last())
        app.links.complete(Unit)
        waitFor("the music on the speaker") { speaker.told == listOf("load first true") }
        speaker.says("PLAYING", 1_000)
        waitFor("music") { music.isPlaying }
        assertEquals(listOf("load first true"), speaker.told)
        assertEquals("the phone stays silent", 0, phoneStarts)
    }

    /** On a slow phone the speaker has the song before the music goes on. */
    @Test
    fun aSpeakerThatIsFasterThanThePhoneIsToldToPlay() = onAPhone {
        vm.togglePlayPause()
        waitFor("music") { music.isPlaying }
        sounds()
        phoneStarts = 0
        val phone = vm.clipMusic
        vm.clipMusic = object : ClipMusic by phone {
            override fun goOn() {
                Handler(Looper.getMainLooper()).postDelayed(phone::goOn, 300L)
            }
        }
        speaker.join()
        waitFor("the song on the speaker") { speaker.told == listOf("load first false") }
        speaker.says("PAUSED", 1_000)
        waitFor("the music goes on") { speaker.told == listOf("load first false", "play") }
        speaker.says("PLAYING", 1_000)
        waitFor("music") { music.isPlaying }
        assertEquals("the phone stays silent", 0, phoneStarts)
    }

    @Test
    fun aSpeakerChosenOverSilenceStaysSilentAfterThePreview() = onAPhone {
        tap()
        clip.says(1, READY, SOUNDING)
        speaker.join()
        waitFor("the song on the speaker") { speaker.told.isNotEmpty() }
        assertEquals(listOf("load first false"), speaker.told)
        assertNull(vm.clips.ui.value.live)
        assertFalse(music.playWhenReady)
    }

    @Test
    fun aSpeakerOutOfReachHoldsNothingUp() = onASpeaker {
        for (heardThePause in listOf(true, false)) {
            speaker.told.clear()
            speaker.loseConnection()
            sounds()
            settle()
            assertEquals("nobody can tell it", emptyList<String>(), speaker.told)
            clip.says(clip.addresses.size, ENDED)
            assertNull(vm.clips.ui.value.live)
            waitFor("the music goes on") { music.playWhenReady }
            settle()
            speaker.findConnection()
            speaker.says(if (heardThePause) "PAUSED" else "PLAYING", 40_000)
            assertEquals(if (heardThePause) listOf("play") else emptyList(), speaker.told)
            speaker.says("PLAYING", 40_000)
            waitFor("music") { music.isPlaying }
        }
        assertEquals(0, phoneStarts)
    }

    @Test
    fun aMemberControlsTheMusicOnTheSpeakerButNotOverAPreview() = onASpeaker {
        val here = remoteSnapshot(listOf("first"), pending = false)
        val phone = FfiConnectDevice("phone", "Phone", FfiDevicePlatform.ANDROID, true, 1L, here)
        vm.updateUiStateForTest { it.copy(config = it.config.copy(deviceId = "phone")) }
        vm.connectController.launchConnectWsDial(checkNotNull(SoulbeetCoreProvider.getOrNull()), vm.uiState.value.config)
        val room = checkNotNull(stub.capturedEventListener)
        room.onConnectStateChanged(FfiConnectState(true, listOf(phone), "phone", mapOf("phone" to here)))
        fun press(action: FfiMemberAction) {
            room.onConnectEvent(FfiConnectEvent.MemberCommand(FfiMemberCommand("first", 0uL, music.isPlaying, action)))
            settle()
        }
        waitFor("an offer") { shown.lastOrNull()?.run { first.isPlaying && second != null } == true }
        press(FfiMemberAction.Pause)
        assertEquals(listOf("pause"), speaker.told)
        speaker.says("PAUSED", 32_000)
        settle()
        press(FfiMemberAction.Play)
        assertEquals(listOf("pause", "play"), speaker.told)
        speaker.says("PLAYING", 32_000)
        settle()
        speaker.told.clear()

        sounds()
        speaker.says("PAUSED", 34_000)
        waitFor("a pause for the others and nothing for members") { shown.last().run { !first.isPlaying && second == null } }
        press(FfiMemberAction.Play)
        assertEquals("a", vm.clips.ui.value.live?.key)
        assertEquals(listOf("pause"), speaker.told)
        clip.says(1, ENDED)
        waitFor("the music again") { speaker.told.last() == "play" }
        speaker.says("PLAYING", 34_000)
        waitFor("a new offer") { shown.last().run { first.isPlaying && second != null } }
    }

    /** The music stays as it is, whatever comes. The speaker heard [told] and nothing more. */
    private fun assertStaysPaused(vararg told: String) {
        settle(Duration.ofSeconds(40))
        assertNull(vm.clips.ui.value.live)
        assertFalse(music.playWhenReady)
        assertEquals(told.toList(), speaker.told)
        assertEquals("the phone stays silent", 0, phoneStarts)
        assertEquals(listOf("first"), app.announced)
    }

    /** The preview is over, the music plays on the speaker again, and nobody counted it twice. */
    private fun assertGoesOn(vararg told: String) {
        waitFor("the music again") { speaker.told.lastOrNull() == "play" }
        speaker.says("PLAYING", 34_000)
        waitFor("music") { music.isPlaying }
        settle()
        assertNull(vm.clips.ui.value.live)
        assertEquals(told.toList(), speaker.told)
        assertEquals("the phone stays silent", 0, phoneStarts)
        assertEquals(listOf("first"), app.announced)
        speaker.told.clear()
    }

    private fun assertOnePressStartsThePhone() {
        vm.togglePlayPause()
        waitFor("music on the phone") { music.isPlaying }
        assertEquals(1, phoneStarts)
    }

    @Test
    fun aSpeakerThatLeavesAsAPreviewEndsNeverStartsThePhone() = onASpeaker {
        sounds()
        speaker.says("PAUSED", 34_000)
        moment()
        clip.says(1, ENDED)
        speaker.leave()
        assertWaits(34_000)
        assertOnePressStartsThePhone()
    }

    @Test
    fun offlineOnlyDuringAPreviewNeverStartsThePhone() = onASpeaker {
        sounds()
        speaker.says("PAUSED", 34_000)
        moment()
        try {
            vm.setOfflineOnly(true)
            waitFor("offline") { vm.uiState.value.config.offlineOnly && music.offlineOnly }
            assertNull("the speaker needs the server", music.castName)
            assertWaits(34_000)
            assertOnePressStartsThePhone()
        } finally {
            vm.setOfflineOnly(false)
            waitFor("online") { !vm.uiState.value.config.offlineOnly && !music.offlineOnly }
            settle()
        }
    }

    @Test
    fun anotherDeviceOrSpeakerChosenDuringAPreviewNeverStartsThePhone() = onASpeaker {
        sounds()
        speaker.says("PAUSED", 34_000)
        moment()
        repository.setRemoteControlling(true)
        assertNull("the other device plays now", music.castName)
        assertWaits(34_000)
        repository.setRemoteControlling(false)
        speaker.told.clear()
        speaker.join()
        waitFor("the song on the other speaker") { speaker.told.isNotEmpty() }
        assertStaysPaused("load first false")
        assertEquals(34_000L, speaker.place)
    }

    @Test
    fun whoPressesPlayAndPauseOnTheSpeakerItselfDecides() = onASpeaker {
        sounds()
        speaker.says("PAUSED", 34_000)
        settle()
        speaker.says("PLAYING", 34_000)
        moment()
        assertNull("the preview makes room", vm.clips.ui.value.live)
        assertTrue(music.isPlaying)
        speaker.says("PAUSED", 36_000)
        assertStaysPaused("pause")
    }

    @Test
    fun aPauseOnTheSpeakerItselfWhileAPreviewLoadsStands() = onASpeaker {
        tap()
        speaker.says("PAUSED", 34_000)
        moment()
        assertFalse("the preview is over", clip.says(1, READY))
        assertStaysPaused()
    }

    @Test
    fun aPreviewOverPausedMusicLeavesItPaused() = onASpeaker {
        settle()
        speaker.says("PAUSED", 34_000)
        settle()
        tap()
        clip.says(1, READY, SOUNDING)
        settle()
        assertEquals("a", vm.clips.ui.value.live?.key)
        clip.says(1, ENDED)
        assertStaysPaused()
    }

    @Test
    fun aSongThatStillLoadsOnTheSpeakerWaitsToo() = onAPhone {
        vm.togglePlayPause()
        waitFor("music") { music.isPlaying }
        speaker.join()
        waitFor("the song on the speaker") { speaker.told == listOf("load first true") }
        phoneStarts = 0
        speaker.says("WAITING", 0)
        tap()
        clip.says(1, READY, SOUNDING)
        moment()
        speaker.says("PLAYING", 100)
        assertEquals("as soon as it hears it", listOf("load first true", "pause"), speaker.told)
        speaker.says("PAUSED", 200)
        settle()
        assertEquals("a", vm.clips.ui.value.live?.key)
        clip.says(1, ENDED)
        assertGoesOn("load first true", "pause", "play")
    }

    @Test
    fun oneAfterTheOtherPausesTheSpeakerOnce() = onASpeaker {
        settle()
        vm.clips.list(MUSIC_RESULTS, "tidal", true, setOf("a", "b"))
        vm.clips.see(MUSIC_RESULTS, listOf("a", "b"))
        waitFor("the answer") { vm.clips.ui.value.rows[MUSIC_RESULTS]?.get("b")?.state == FfiRowClip.READY }
        for (secondSounds in listOf(true, false)) {
            sounds()
            vm.clips.tap(MUSIC_RESULTS, "b")
            val second = clip.addresses.size
            speaker.says("PAUSED", 34_000)
            if (secondSounds) {
                clip.says(second, READY, SOUNDING)
                settle()
                assertEquals("b", vm.clips.ui.value.live?.key)
                clip.says(second, ENDED)
            }
            assertGoesOn("pause", "play")
        }
    }

    @Test
    fun aPreviewThatFailsAsItSoundsLeavesTheMusicPlaying() = onASpeaker {
        settle()
        tap()
        clip.says(1, READY, FAILED)
        assertGoesOn("pause", "play")
    }

    @Test
    fun whateverCoversThePageOrPutsItAwayLetsTheSpeakerGoOn() = onASpeaker {
        settle()
        for (leave in listOf({ vm.clips.show(null) }, { vm.clips.putAway() })) {
            sounds()
            speaker.says("PAUSED", 34_000)
            leave()
            assertGoesOn("pause", "play")
            vm.clips.comeBack()
            vm.clips.show(MUSIC_RESULTS)
        }
    }

    @Test
    fun whatTheListenerPressesDuringAPreviewStands() = onASpeaker {
        settle()
        sounds()
        speaker.says("PAUSED", 34_000)
        vm.togglePlayPause()
        assertGoesOn("pause", "play")

        sounds()
        speaker.says("PAUSED", 34_000)
        vm.seekTo(60_000)
        moment()
        speaker.says("PAUSED", 60_000)
        assertStaysPaused("pause", "seek")
        assertEquals(60_000.0, vm.playbackPositionMs.value.toDouble(), 1_000.0)

        speaker.told.clear()
        vm.togglePlayPause()
        assertGoesOn("play")
        sounds()
        speaker.says("PAUSED", 34_000)
        vm.skipNext()
        assertStaysPaused("pause", "stop", "load second false")
        assertEquals("second", music.currentTrackId)
    }

    @Test
    fun aCallOrAnotherDeviceDuringAPreviewLeavesTheSpeakerPaused() = onASpeaker {
        settle()
        val here = remoteSnapshot(listOf("first"), pending = false)
        val phone = FfiConnectDevice("phone", "Phone", FfiDevicePlatform.ANDROID, true, 1L, here)
        vm.updateUiStateForTest { it.copy(config = it.config.copy(deviceId = "phone")) }
        vm.connectController.launchConnectWsDial(checkNotNull(SoulbeetCoreProvider.getOrNull()), vm.uiState.value.config)
        val room = checkNotNull(stub.capturedEventListener)
        room.onConnectStateChanged(FfiConnectState(true, listOf(phone), "phone", mapOf("phone" to here)))
        val ways = listOf(
            { room.onConnectEvent(FfiConnectEvent.Command("web", FfiConnectCommand.Pause)) },
            { clip.says(clip.addresses.size, INTERRUPTED) },
        )
        for (happens in ways) {
            sounds()
            speaker.says("PAUSED", 34_000)
            settle()
            happens()
            assertStaysPaused("pause")
            speaker.told.clear()
            vm.togglePlayPause()
            assertGoesOn("play")
        }
    }

    @Test
    fun aSpeakerThatIsLostForGoodNeverStartsThePhone() = onASpeaker {
        speaker.loseConnection()
        sounds()
        clip.says(1, ENDED)
        settle()
        speaker.leave()
        assertWaits(30_000)
    }
}
