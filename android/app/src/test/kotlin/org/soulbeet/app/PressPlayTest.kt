package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.session.MediaLibraryService
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.awaitCancellation
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** A mix was paused in its second song. The Play buttons of what is in the player go on there. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class PressPlayTest {
    private val queue = listOf("first", "second", "third")
    private val stub = ConnectRemoteControlTest.StubCoreClient((queue + "other").associateWith { sampleTrack(it, it, "Artist") })

    /** Its songs never load, so the player stays where it is. */
    private val core = object : CoreClient by stub {
        override suspend fun loadPlaybackSession() = FfiPersistedPlaybackSession(queue, 1u, 32_000uL, false, "Late Night", 1L)
        override suspend fun resolvePlaybackSourceWithOffline(
            trackId: String,
            profile: FfiAudioQualityProfile,
            offlineOnly: Boolean,
        ): FfiPlaybackSource = awaitCancellation()
    }

    private val mix = SoulbeetApiClient().parseContextualMix(
        JSONObject("""{"slug": "late_night", "title": "Late Night", "track_count": 25, "navidrome_playlist_id": "pl-late_night"}"""),
    )
    private val shared = FfiShareBatchTrack(
        "share", "second", "Artist", "Album", 180u, "second", "al-1", "second", FfiShareBatchTrackStatus.READY,
    )

    private fun waitFor(what: String, done: () -> Boolean) = waitForPlayer(what, stepMs = 100L, mostMs = 60_000L, done = done)

    private fun withPausedMix(check: (MainViewModel) -> Unit) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val store = ViewModelStore()
        SoulbeetMediaRepository.shared.reset()
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            waitFor("the saved queue") { !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == "second" }
            vm.updateUiStateForTest { it.copy(playbackOrigin = PlaybackOrigin.Mix("late_night", "pl-late_night"), contextualMixes = listOf(mix)) }
            check(vm)
        } finally {
            store.clear()
            service.destroy()
            SoulbeetCoreProvider.clear()
            SoulbeetMediaRepository.shared.reset()
        }
    }

    @Test
    fun aPausedMixAndItsSongGoOnWhereTheyWereAndPauseAgain() = withPausedMix { vm ->
        val song = sampleTrack("second", "second", "Artist")
        val buttons = linkedMapOf<String, () -> Unit>(
            "the card of the mix" to { vm.pressMix(mix) },
            "the song in Search" to { vm.pressSearchTrack(song) },
            "the song somebody shared" to { vm.playSharedBatchTrack(shared) },
        )
        for ((what, press) in buttons) {
            for (plays in listOf(true, false)) {
                press()
                waitFor("$what: ${if (plays) "Play" else "Pause"}") { vm.uiState.value.playback.playWhenReady == plays }
                val now = vm.uiState.value
                assertEquals(what, plays, now.playsMix(mix))
                assertEquals(what, plays, now.playsSong("second"))
                assertEquals(what, queue, now.playback.queueTrackIds)
                assertEquals(what, 1, now.playback.currentIndex)
                assertEquals(what, 32_000L, vm.playbackPositionMs.value)
            }
        }
    }

    @Test
    fun anotherSongStartsItsOwnQueue() = withPausedMix { vm ->
        vm.pressSearchTrack(sampleTrack("other", "other", "Artist"))
        waitFor("the other song") { vm.uiState.value.playback.currentTrackId == "other" }
        assertEquals(listOf("other"), vm.uiState.value.playback.queueTrackIds)
        assertEquals(false, vm.uiState.value.holdsMix(mix))
    }

    @Test
    fun aSongThatPlaysOnAnotherDeviceIsPausedThere() = withPausedMix { vm ->
        val snapshot = remoteSnapshot(listOf("other", "second"), at = 0, pending = false)
        val kitchen = FfiConnectDevice("kitchen", "Kitchen", FfiDevicePlatform.WEB, true, 1L, snapshot)
        vm.onConnectStateUpdated(FfiConnectState(true, listOf(kitchen), "kitchen", mapOf("kitchen" to snapshot)))
        vm.selectRemoteDeviceToControl("kitchen")
        waitFor("the song there") { vm.uiState.value.playsSong("other") }
        assertEquals("nobody knows the mix there", false, vm.uiState.value.holdsMix(mix))
        vm.pressSearchTrack(sampleTrack("other", "other", "Artist"))
        waitFor("the press") { stub.sentCommands.isNotEmpty() }
        assertEquals(listOf("kitchen" to FfiConnectCommand.TogglePlay), stub.sentCommands.toList())
    }
}
