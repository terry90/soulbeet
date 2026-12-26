package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.session.MediaLibraryService
import androidx.test.core.app.ApplicationProvider
import java.io.File
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.time.Duration
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.tv.tvHandoff
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class PhoneQueueConnectTest {
    private suspend fun awaitMain(condition: () -> Boolean) {
        var rounds = 0
        val reached = withTimeoutOrNull(30_000) {
            while (!condition()) {
                rounds++
                shadowOf(Looper.getMainLooper()).idle()
                delay(1)
            }
            true
        }
        // One round can last longer than the limit on a busy machine. What was reached is not asked
        // again: a song that is read this fast stops and goes on all the time.
        assertTrue("$rounds rounds: ${SoulbeetMediaRepository.shared.playbackState.value}", reached == true || condition())
    }

    private val phoneIds = listOf("first", "second")

    /** Ten hours without a byte on the disk, because under Robolectric a song plays as fast as it is read. */
    private val silence by lazy {
        val size = 10 * 3_600 * 16_000
        val head = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN)
        head.put("RIFF".toByteArray()).putInt(36 + size).put("WAVEfmt ".toByteArray()).putInt(16)
        head.putShort(1).putShort(1).putInt(8_000).putInt(16_000).putShort(2).putShort(16)
        head.put("data".toByteArray()).putInt(size)
        File.createTempFile("silence", ".wav").apply {
            deleteOnExit()
            RandomAccessFile(this, "rw").use {
                it.write(head.array())
                it.setLength(44L + size)
            }
        }
    }

    private fun withDelayedQueue(
        saved: FfiPersistedPlaybackSession?,
        followPlayingDevice: Boolean = false,
        check: suspend (MainViewModel, FfiConnectState) -> Unit,
    ) = runBlocking {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val preferences = AppPreferencesStore(app)
        if (followPlayingDevice) preferences.setFollowPlayingDevice(true)
        val tracks = (phoneIds + listOf("x", "y")).associateWith { sampleTrack(it, it, "Artist") }
        val readStarted = CompletableDeferred<Unit>()
        val proceed = CompletableDeferred<Unit>()
        val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks) {
            override suspend fun loadPlaybackSession(): FfiPersistedPlaybackSession? {
                readStarted.complete(Unit)
                proceed.await()
                return saved
            }

            override suspend fun resolvePlaybackSourceWithOffline(
                trackId: String,
                profile: FfiAudioQualityProfile,
                offlineOnly: Boolean,
            ): FfiPlaybackSource = FfiPlaybackSource.LocalFile(silence.path, "wav", null)
        }
        val web = buildPlaybackSnapshotFromState(
            MediaPlaybackUiState(currentTrackId = "pc", queueTrackIds = listOf("pc"), isPlaying = true),
            0L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF,
        )
        val pc = FfiConnectDevice("web", "PC", FfiDevicePlatform.WEB, true, 1L, web)
        val online = FfiConnectState(true, listOf(pc), pc.deviceId, mapOf(pc.deviceId to web))
        val store = ViewModelStore()
        SoulbeetMediaRepository.shared.reset()
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            awaitMain { readStarted.isCompleted && !vm.uiState.value.isBooting }
            vm.updateUiStateForTest { it.copy(config = it.config.copy(deviceId = "phone")) }
            vm.onConnectStateUpdated(online)
            assertFalse(vm.uiState.value.isRemoteControlling)
            proceed.complete(Unit)
            check(vm, online)
        } finally {
            proceed.complete(Unit)
            store.clear()
            service.destroy()
            ControlledPlayer.show(null)
            SoulbeetCoreProvider.clear()
            SoulbeetMediaRepository.shared.reset()
            preferences.setFollowPlayingDevice(false)
        }
    }

    @Test
    fun followingThePlayingDeviceKeepsThePausedPhoneQueueAndPosition() {
        val saved = FfiPersistedPlaybackSession(phoneIds, 1u, 32_000uL, false, "Phone", 1L)
        withDelayedQueue(saved, followPlayingDevice = true) { vm, online ->
            awaitMain { vm.phoneQueueChecked && vm.uiState.value.queueTracks.size == 2 }
            assertEquals("web", vm.controlledDeviceId.value)
            vm.onAppForegrounded()
            vm.onConnectStateUpdated(online)
            assertEquals("pc", vm.uiState.value.effectivePlayback.currentTrackId)
            assertEquals(phoneIds, vm.uiState.value.playback.queueTrackIds)
            assertFalse(vm.uiState.value.playback.playWhenReady)
            vm.switchToLocalControl()
            vm.onAppForegrounded()
            vm.onConnectStateUpdated(online)
            assertEquals("second", vm.uiState.value.effectivePlayback.currentTrackId)
            awaitMain { vm.playbackPositionMs.value == 32_000L }
        }
    }

    @Test
    fun changingAutomaticControlRechecksTheCurrentDevicesButKeepsManualControl() {
        val saved = FfiPersistedPlaybackSession(phoneIds, 1u, 32_000uL, false, "Phone", 1L)
        withDelayedQueue(saved) { vm, _ ->
            awaitMain { vm.phoneQueueChecked && vm.uiState.value.queueTracks.size == 2 }
            assertFalse(vm.uiState.value.isRemoteControlling)
            vm.setFollowPlayingDevice(true)
            awaitMain { vm.uiState.value.isRemoteControlling }
            vm.setFollowPlayingDevice(false)
            awaitMain { !vm.uiState.value.isRemoteControlling }
            vm.selectRemoteDeviceToControl("web")
            vm.setFollowPlayingDevice(true)
            awaitMain { vm.uiState.value.config.followPlayingDevice }
            vm.setFollowPlayingDevice(false)
            awaitMain { !vm.uiState.value.config.followPlayingDevice }
            assertEquals("web", vm.controlledDeviceId.value)
        }
    }

    @Test
    fun webArrivesBeforeThePhoneQueueThenReconnectsAfterManualControl() {
        val saved = FfiPersistedPlaybackSession(phoneIds, 1u, 32_000uL, false, "Phone", 1L)
        withDelayedQueue(saved) { vm, online ->
            awaitMain { vm.uiState.value.queueTracks.size == 2 && vm.playbackPositionMs.value == 32_000L }
            vm.onConnectStateUpdated(online)
            assertEquals(phoneIds, vm.uiState.value.effectivePlayback.queueTrackIds)
            vm.selectRemoteDeviceToControl("web")
            assertTrue(vm.uiState.value.isRemoteControlling)
            assertEquals("pc", vm.uiState.value.effectivePlayback.currentTrackId)
            assertEquals(phoneIds, vm.uiState.value.playback.queueTrackIds)
            vm.switchToLocalControl()
            vm.onConnectStateUpdated(null)
            vm.onConnectStateUpdated(online)
            assertFalse(vm.uiState.value.isRemoteControlling)
            assertEquals("second", vm.uiState.value.effectivePlayback.currentTrackId)
            assertEquals(32_000L, vm.playbackPositionMs.value)
        }
    }

    @Test
    fun musicThatArrivesIsAChoiceOfMusicAndAPausedSongStaysPaused() {
        val saved = FfiPersistedPlaybackSession(phoneIds, 1u, 32_000uL, false, "Phone", 1L)
        withDelayedQueue(saved) { vm, online ->
            awaitMain { vm.uiState.value.queueTracks.size == 2 }
            vm.connectController.attachCore(SoulbeetCoreProvider.getOrNull()!!)
            vm.selectRemoteDeviceToControl("web")
            val before = vm.musicChoice()
            val paused = online.snapshots.getValue("web").copy(
                isPlaying = false, songId = "first", queueSongIds = listOf("first"), positionMs = 61_000uL,
            )
            val arrives = FfiConnectCommand.TransferPlayback("web", paused, moveId = "m1")
            vm.connectController.enqueueConnectCommand(arrives, "web")
            awaitMain { vm.uiState.value.playback.queueTrackIds == listOf("first") && !vm.uiState.value.isRemoteControlling }
            assertNotEquals(before, vm.musicChoice())
            assertFalse(vm.uiState.value.playback.playWhenReady)
            awaitMain { vm.playbackPositionMs.value == 61_000L }
        }
    }

    @Test
    @Config(qualifiers = "television")
    fun emptyTvOffersTheOtherQueueWithoutTakingControlOnReconnect() {
        val saved = FfiPersistedPlaybackSession(phoneIds, 1u, 32_000uL, false, "TV", 1L)
        withDelayedQueue(saved) { vm, online ->
            awaitMain { vm.uiState.value.queueTracks.size == 2 }
            SoulbeetMediaRepository.shared.reset()
            vm.updateUiStateForTest {
                it.copy(config = it.config.copy(
                    serverUrl = "https://music.test", authKind = StoredAuthKind.BEARER, authToken = "test", deviceId = "tv",
                ))
            }
            vm.onConnectStateUpdated(null)
            vm.onConnectStateUpdated(online)
            assertFalse(vm.uiState.value.isRemoteControlling)
            assertEquals("web", vm.uiState.value.tvHandoff?.deviceId)
        }
    }

    @Test
    fun emptyPhoneFollowsPlaybackButRespectsUseLocalAcrossAReconnect() = withDelayedQueue(null) { vm, online ->
        awaitMain { vm.uiState.value.isRemoteControlling }
        assertEquals("pc", vm.uiState.value.effectivePlayback.currentTrackId)
        vm.switchToLocalControl()
        vm.onConnectStateUpdated(null)
        vm.onConnectStateUpdated(online)
        assertFalse(vm.uiState.value.isRemoteControlling)
        assertTrue(vm.uiState.value.effectivePlayback.queueTrackIds.isEmpty())
    }

    private fun pick(id: String) = TriageCardItem(
        discovery = FfiDiscoveryTrack(
            id = "d-$id", songId = id, artist = "Artist", title = id, album = "Album", folderPath = null,
            profileSlug = null, mixSlug = null, status = "pending", createdAt = "2026-12-01T12:00:00Z",
            expiresAt = null, reasonJson = null, excludeFromCoreTaste = false, updatedAt = 1_700_000_000L,
        ),
        track = sampleTrack(id, id, "Artist"),
        isOfflineCached = false,
    )

    @Test
    fun theQueueOfThePhoneComesBackFromBehindNewPicks() {
        val saved = FfiPersistedPlaybackSession(phoneIds, 1u, 32_000uL, false, "Phone", 1L)
        val picks = listOf(pick("x"), pick("y"))
        val ends = listOf<Pair<String, MainViewModel.() -> Unit>>(
            "the pick that plays pressed again" to { playTriageFrom(picks[1]) },
            "Next" to { skipNext() },
            "Drop" to { dropDiscoveryTrackWithUndo("y", "y", "d-y") },
        )
        for ((what, end) in ends) withDelayedQueue(saved) { vm, _ ->
            awaitMain { vm.uiState.value.queueTracks.size == 2 && vm.playbackPositionMs.value == 32_000L }
            vm.updateUiStateForTest { it.copy(triageDeck = picks) }
            vm.playTriageFrom(picks[1])
            // The player works on a clock that stands still unless the test moves it.
            awaitMain {
                shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(5))
                vm.uiState.value.playback.run { queueTrackIds == listOf("x", "y") && isPlaying }
            }
            assertTrue("$what: the queue waits", vm.uiState.value.playback.queueWaits)

            vm.end()
            awaitMain { vm.uiState.value.playback.queueTrackIds == phoneIds }
            assertEquals(what, "second", vm.uiState.value.playback.currentTrackId)
            assertFalse(what, vm.uiState.value.playback.isPlaying || vm.uiState.value.playback.queueWaits)
            awaitMain { vm.playbackPositionMs.value == 32_000L }
        }
    }
}
