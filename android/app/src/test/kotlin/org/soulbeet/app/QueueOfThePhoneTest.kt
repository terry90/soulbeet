package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.common.Player
import androidx.media3.session.MediaLibraryService
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** What another device decides about the songs of the paused queue here, with the real service. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class QueueOfThePhoneTest {
    private val queued = listOf("a", "b", "c")

    private class Phone(val vm: MainViewModel, val player: Player) {
        val queue: String
            get() = (0 until player.mediaItemCount).joinToString(" ") {
                val id = AutoBrowseTree.resolveTrackId(player.getMediaItemAt(it))
                if (it == player.currentMediaItemIndex) "*$id" else "$id"
            } + if (player.playWhenReady) " plays" else " paused at ${player.currentPosition / 1000}"

        fun until(what: String, condition: () -> Boolean) {
            val end = System.nanoTime() + Duration.ofSeconds(20).toNanos()
            while (!condition()) {
                if (System.nanoTime() > end) throw AssertionError("$what: $queue")
                shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(5))
                Thread.sleep(2)
            }
        }

        fun shows(expected: String, what: String) {
            until("$what, not $expected") { queue == expected }
            // Nothing that is still on its way changes it.
            repeat(50) {
                shadowOf(Looper.getMainLooper()).idle()
                Thread.sleep(2)
            }
            assertEquals(what, expected, queue)
        }

        /** The last New pick stands here, paused. */
        fun pausedPick(id: String) {
            val pick = sampleTrack(id, id, "Artist")
            vm.playQueue(listOf(pick), sourceLabel = AutoBrowseTree.NEW_PICKS_LABEL, isNewPicks = true)
            until("the pick plays") { queue == "*$id plays" && vm.uiState.value.playback.queueWaits }
            player.pause()
            // The app hears of the pause a moment after the player.
            shows("*$id paused at 0", "the pick is paused")
        }
    }

    private fun kitchen(songs: List<String>) = FfiConnectDevice(
        "kitchen", "Kitchen", FfiDevicePlatform.WEB, true, 1L,
        buildPlaybackSnapshotFromState(
            MediaPlaybackUiState(currentTrackId = songs.first(), queueTrackIds = songs, isPlaying = true, durationMs = 180_000L),
            0L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF,
        ),
    )

    private fun asked(songId: String, mode: PendingDropMode) = DeleteGuardPreviewUi(
        songId = songId,
        trackTitle = songId,
        trackArtist = "Artist",
        isPendingDiscovery = mode == PendingDropMode.DropDiscovery,
        discoveryTrackId = null,
        canDelete = mode == PendingDropMode.DeleteFromLibrary,
        soleOwner = mode == PendingDropMode.DeleteFromLibrary,
        otherListeners = emptyList(),
        ownPlaylists = emptyList(),
        blockReason = null,
    )

    /** a, b and c stand on b at 32 seconds, paused. */
    private fun withPhone(check: Phone.() -> Unit) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val stub = ConnectRemoteControlTest.StubCoreClient((queued + "x").associateWith { sampleTrack(it, it, "Artist") })
        val core = object : CoreClient by stub {
            override suspend fun loadPlaybackSession() =
                FfiPersistedPlaybackSession(queued, 1u, 32_000uL, false, "Phone", 1L)
        }
        val store = ViewModelStore()
        SoulbeetMediaRepository.shared.reset()
        SoulbeetCoreProvider.install(core)
        val building = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = building.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            val player = SoulbeetMediaLibraryService::class.java.getDeclaredField("player")
                .apply { isAccessible = true }.get(building.get()) as Player
            val phone = Phone(vm, player)
            phone.until("the queue is here") { !vm.uiState.value.isBooting && vm.uiState.value.playback.queueTrackIds == queued }
            phone.check()
        } finally {
            store.clear()
            building.destroy()
            SoulbeetCoreProvider.clear()
            SoulbeetMediaRepository.shared.reset()
        }
    }

    @Test
    fun theQueueComesBackWhenTheLastPickStandsPausedAndIsDroppedOnAnotherDevice() = withPhone {
        pausedPick("x")
        vm.applyRemoteCurationPatch(FfiCurationPatch("x", starred = null, rating = null, dropped = true, kept = null))
        shows("a *b c paused at 32", "the queue behind it")
    }

    @Test
    fun whatWasDecidedOnAnotherDeviceCountsForTheQueueHere() {
        for (behindAPick in listOf(false, true)) for (mode in PendingDropMode.entries) withPhone {
            val what = "$mode, behind a pick: $behindAPick"
            if (behindAPick) pausedPick("x")
            val connected = kitchen(listOf("b", "z"))
            vm.onConnectStateUpdated(FfiConnectState(true, listOf(connected), "kitchen", mapOf("kitchen" to connected.snapshot!!)))
            vm.selectRemoteDeviceToControl("kitchen")
            vm.confirmGuardedRemoval(asked("b", mode))
            until("$what waits for Undo") { vm.uiState.value.removals.isNotEmpty() }
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(5_100))
            until("$what is done") { vm.uiState.value.removals.isEmpty() }
            vm.switchToLocalControl()

            if (behindAPick) {
                shows("*x paused at 0", what)
                vm.skipNext()
            }
            shows(if (mode == PendingDropMode.UnstarAndHide) "a *b c paused at 32" else "a *c paused at 0", what)
        }
    }
}
