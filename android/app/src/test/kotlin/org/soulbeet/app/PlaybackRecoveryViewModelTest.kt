package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.session.MediaLibraryService
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.FailureAction
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository
import java.util.concurrent.atomic.AtomicInteger

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class PlaybackRecoveryViewModelTest {
    private val repository get() = SoulbeetMediaRepository.shared
    private val asked = AtomicInteger()

    private suspend fun awaitMain(condition: () -> Boolean) = withTimeout(5_000) {
        while (!condition()) {
            shadowOf(Looper.getMainLooper()).idle()
            delay(1)
        }
    }

    private suspend fun settle() = repeat(50) {
        shadowOf(Looper.getMainLooper()).idle()
        delay(2)
    }

    private fun withPausedSong(check: suspend (MainViewModel) -> Unit) = runBlocking {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val ids = listOf("first", "second")
        val stub = ConnectRemoteControlTest.StubCoreClient(ids.associateWith { sampleTrack(it, it, "Artist") })
        val core = object : CoreClient by stub {
            override suspend fun loadPlaybackSession() = FfiPersistedPlaybackSession(ids, 0u, 0uL, false, null, 1L)
            override suspend fun resolvePlaybackSourceWithOffline(
                trackId: String,
                profile: FfiAudioQualityProfile,
                offlineOnly: Boolean,
            ): FfiPlaybackSource {
                asked.incrementAndGet()
                throw FfiException.Subsonic(0L, "no")
            }
        }
        val store = ViewModelStore()
        repository.reset()
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            awaitMain { !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == "first" }
            check(vm)
        } finally {
            store.clear()
            service.destroy()
            SoulbeetCoreProvider.clear()
            repository.reset()
        }
    }

    private suspend fun MainViewModel.fail(cause: PlaybackFailure) {
        repository.setNotice(PlaybackNotice.Failed(cause))
        awaitMain { uiState.value.playback.notice == PlaybackNotice.Failed(cause) }
    }

    @Test
    fun retryAsksOnceHoweverOftenItIsPressed() = withPausedSong { vm ->
        vm.recoverPlayback(FailureAction.RETRY)
        settle()
        assertEquals("a song that waits for nothing", 0, asked.get())

        vm.fail(PlaybackFailure.LOAD)
        vm.recoverPlayback(FailureAction.RETRY)
        awaitMain { asked.get() == 1 }
        vm.recoverPlayback(FailureAction.RETRY)
        awaitMain { vm.uiState.value.playback.notice is PlaybackNotice.Failed }
        settle()
        assertEquals(1, asked.get())
        assertEquals("first", vm.uiState.value.playback.currentTrackId)
        assertFalse(vm.uiState.value.playback.playWhenReady)
    }

    @Test
    fun goingOnlinePlaysTheSongThatWaited() = withPausedSong { vm ->
        vm.toggleOfflineOnly().join()
        awaitMain { repository.playbackState.value.offlineOnly && vm.uiState.value.config.offlineOnly }
        vm.fail(PlaybackFailure.OFFLINE_ONLY)
        vm.recoverPlayback(FailureAction.GO_ONLINE)
        awaitMain { asked.get() == 1 }
        assertFalse(vm.uiState.value.config.offlineOnly)
        assertFalse(repository.playbackState.value.offlineOnly)
    }

    @Test
    fun openSettingsMakesRoomForThem() = withPausedSong { vm ->
        vm.setShowNowPlayingSheet(true)
        vm.fail(PlaybackFailure.NO_SERVER)
        vm.recoverPlayback(FailureAction.OPEN_SETTINGS)
        assertTrue(vm.uiState.value.showSettingsSheet)
        assertFalse(vm.uiState.value.showNowPlayingSheet)
        assertEquals(0, asked.get())
    }

    @Test
    fun aSongLeftForASavedOneIsNamed() = withPausedSong { vm ->
        repository.reportSkippedToSaved("Night Drive")
        awaitMain { vm.uiState.value.notice != null }
        assertEquals("Night Drive isn't saved here. Playing a saved song.", vm.uiState.value.notice?.message)
    }
}
