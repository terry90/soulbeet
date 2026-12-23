package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Bundle
import android.os.Looper
import androidx.annotation.OptIn
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewModelScope
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaController
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.SessionToken
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import java.util.Collections
import kotlinx.coroutines.launch
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** The heart of the song that plays, in the lists of the app and in the notification. */
@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en", application = Application::class)
class PlayingHeartTest {
    private val songs = listOf("first", "second").map { sampleTrack(it, it, "Artist").copy(starred = true) }
    private val off: MutableSet<String> = Collections.synchronizedSet(mutableSetOf())
    private val saved: MutableList<String> = Collections.synchronizedList(mutableListOf())
    private val stub = ConnectRemoteControlTest.StubCoreClient(songs.associateBy { it.id })
    private val core = object : CoreClient by stub {
        private fun now(id: String) = songs.find { it.id == id }?.copy(starred = id !in off)
        override suspend fun loadPlaybackSession() =
            FfiPersistedPlaybackSession(songs.map { it.id }, 0u, 0uL, false, null, 1L)
        override suspend fun getTrack(trackId: String) = now(trackId)
        override suspend fun getTracksByIds(ids: List<String>) = ids.mapNotNull(::now)
        override suspend fun listStarredTracks(): List<FfiTrack> = songs.filter { it.id !in off }
        override suspend fun takeHeartOffWithUndo(songId: String) {
            off += songId
            saved += "off, waits"
        }
        override suspend fun sendHeart(songId: String) {
            saved += "off"
        }
        override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long {
            when (mutation) {
                is FfiOutboxMutation.Star -> { off -= mutation.songId; saved += "on" }
                is FfiOutboxMutation.Unstar -> { off += mutation.songId; saved += "off" }
                else -> Unit
            }
            return 1L
        }
    }

    private fun waitFor(what: String, done: () -> Boolean) {
        repeat(600) {
            if (done()) return
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(20L))
            Thread.sleep(4L)
        }
        assertTrue(what, done())
    }

    private fun withPausedSong(check: (MainViewModel, MediaController) -> Unit) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val store = ViewModelStore()
        SoulbeetMediaRepository.shared.reset()
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
        val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
        shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
        val connecting = MediaController.Builder(app, SessionToken(app, name)).buildAsync()
        try {
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            waitFor("the saved song") {
                connecting.isDone && !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == "first"
            }
            vm.viewModelScope.launch { vm.refreshLibrarySnapshot() }
            waitFor("the favorites") { vm.hearts == listOf("first", "second") }
            check(vm, connecting.get())
        } finally {
            MediaController.releaseFuture(connecting)
            store.clear()
            service.destroy()
            SoulbeetCoreProvider.clear()
            SoulbeetMediaRepository.shared.reset()
        }
    }

    private val MainViewModel.hearts get() = uiState.value.starredTracks.map { it.id }

    private val MediaController.heart
        get() = customLayout.singleOrNull {
            it.sessionCommand?.customAction.orEmpty().startsWith(AutoCustomActions.ACTION_STAR_TOGGLE)
        }

    /** What the heart in the notification offers. */
    private val MediaController.offer get() = heart?.displayName.toString()

    @Test
    fun undoSetsTheHeartOfThePlayingSongAgain() = withPausedSong { vm, notification ->
        waitFor("a heart to take off") { notification.offer == "Remove from favorites" }
        vm.takeOffFavorites(songs[0])
        waitFor("the notification shows it") { notification.offer == "Add to favorites" }
        assertEquals(listOf("off, waits"), saved.toList())
        vm.undo(checkNotNull(vm.uiState.value.undoNotice).key)
        waitFor("the heart is saved") { saved.size == 2 }
        assertEquals(listOf("off, waits", "on"), saved.toList())
        assertEquals(listOf("first", "second"), vm.hearts)
        waitFor("the notification follows") { notification.offer == "Remove from favorites" }
    }

    @Test
    fun aPressInTheNotificationBringsTheSongBack() = withPausedSong { vm, notification ->
        vm.takeOffFavorites(songs[0])
        waitFor("the notification shows it") { notification.offer == "Add to favorites" }
        assertEquals(listOf("second"), vm.hearts)
        notification.sendCustomCommand(checkNotNull(notification.heart?.sessionCommand), Bundle.EMPTY)
        waitFor("the song is back") { vm.hearts == listOf("first", "second") }
        assertNull(vm.uiState.value.undoNotice)
        assertEquals(listOf("off, waits", "on"), saved.toList())
        repeat(300) { shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(20L)) }
        assertEquals("nothing goes out later", listOf("off, waits", "on"), saved.toList())
    }
}
