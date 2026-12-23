package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Bundle
import android.os.Looper
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.session.CommandButton
import androidx.media3.session.MediaController
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.SessionResult
import androidx.media3.session.SessionToken
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CompletableDeferred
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
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** The app and the lock screen decide about the same song. The car has the buttons of the lock screen. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class LockScreenDecisionTest {
    private val repository get() = SoulbeetMediaRepository.shared

    /** Changes the song like the local database does when a decision is written down. */
    private class Core(stub: ConnectRemoteControlTest.StubCoreClient, vararg songs: FfiTrack) : CoreClient by stub {
        val songs = ConcurrentHashMap(songs.associateBy { it.id })
        val sent = CopyOnWriteArrayList<FfiOutboxMutation>()

        /** Reading a song takes until this is done. The answer is what stood there before. */
        @Volatile
        var slow: CompletableDeferred<Unit>? = null

        override suspend fun getTrack(trackId: String): FfiTrack? = songs[trackId].also { slow?.await() }

        override suspend fun getTracksByIds(ids: List<String>) = ids.mapNotNull { songs[it] }

        override suspend fun listDiscoveryTriage(pendingOnly: Boolean): List<FfiDiscoveryTrack> =
            songs.values.filter { it.isDiscovery }.map {
                FfiDiscoveryTrack(
                    id = "pick-${it.id}", songId = it.id, artist = it.artistName, title = it.title, album = it.albumName,
                    folderPath = null, profileSlug = "fresh_picks", mixSlug = null, status = "pending", createdAt = null,
                    expiresAt = null, reasonJson = null, excludeFromCoreTaste = false, updatedAt = 0L,
                )
            }

        override suspend fun loadPlaybackSession() =
            FfiPersistedPlaybackSession(listOf("song", "next"), 0u, 0uL, false, null, 1L)

        override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long {
            sent += mutation
            when (mutation) {
                is FfiOutboxMutation.Keep -> songs.computeIfPresent(mutation.songId) { _, it -> it.copy(isDiscovery = false) }
                is FfiOutboxMutation.Star ->
                    songs.computeIfPresent(mutation.songId) { _, it -> it.copy(isDiscovery = false, starred = true) }
                is FfiOutboxMutation.Unstar -> songs.computeIfPresent(mutation.songId) { _, it -> it.copy(starred = false) }
                is FfiOutboxMutation.Rate ->
                    songs.computeIfPresent(mutation.songId) { _, it -> it.copy(userRating = mutation.rating.toLong()) }
                else -> Unit
            }
            return sent.size.toLong()
        }
    }

    private class Phone(val vm: MainViewModel, val core: Core, val lockScreen: MediaController) {
        val buttons get() = lockScreen.customLayout.map { it.displayName.toString() }
        val song get() = checkNotNull(vm.uiState.value.playingSong)
        fun decide(decision: SongDecision) = vm.decisions.decide(song, decision)
    }

    private fun waitFor(what: String, done: () -> Boolean) {
        repeat(300) {
            if (done()) return
            shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(20L))
            Thread.sleep(4L)
        }
        assertTrue(what, done())
    }

    private fun settle() = repeat(20) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(50L))
        Thread.sleep(4L)
    }

    private fun Phone.press(button: CommandButton): Int {
        val answer = lockScreen.sendCustomCommand(checkNotNull(button.sessionCommand), Bundle.EMPTY)
        waitFor("an answer") { answer.isDone }
        return answer.get().resultCode
    }

    private fun Phone.shows(vararg names: String) {
        waitFor("${names.toList()}, not $buttons") { buttons == names.toList() }
        settle()
        assertEquals("it stays", names.toList(), buttons)
    }

    private fun playing(
        isDiscovery: Boolean,
        slow: CompletableDeferred<Unit>? = null,
        check: Phone.() -> Unit,
    ) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val core = Core(
            ConnectRemoteControlTest.StubCoreClient(emptyMap()),
            sampleTrack("song", "Paper Lanterns", "Static Harbor").copy(isDiscovery = isDiscovery),
            sampleTrack("next", "Moth Lantern", "Hollow Pines").copy(isDiscovery = true),
        )
        core.slow = slow
        val store = ViewModelStore()
        repository.reset()
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        var lockScreen: MediaController? = null
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
            vm.coreClientProvider = { core }
            val connecting = MediaController.Builder(app, SessionToken(app, name)).buildAsync()
            waitFor("the song") {
                connecting.isDone && !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == "song"
            }
            lockScreen = connecting.get()
            repository.setLibrarySecondaryAction(LibrarySecondaryAction.DISLIKE_SKIP)
            Phone(vm, core, lockScreen).check()
        } finally {
            slow?.complete(Unit)
            lockScreen?.release()
            store.clear()
            service.destroy()
            SoulbeetCoreProvider.clear()
            repository.reset()
        }
    }

    @Test
    fun aSongKeptInTheAppCanNoLongerBeDroppedOnTheLockScreen() = playing(isDiscovery = true) {
        shows("Keep", "Drop")
        val drop = lockScreen.customLayout[1]
        decide(SongDecision.KEEP)
        shows("Add to favorites", "1★ & Skip")
        assertFalse(
            "the car reads it from the song",
            checkNotNull(lockScreen.currentMediaItem?.mediaMetadata?.extras).getBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY),
        )

        assertNotEquals("a late Drop", SessionResult.RESULT_SUCCESS, press(drop))
        assertEquals(listOf<FfiOutboxMutation>(FfiOutboxMutation.Keep("song", "pick-song", null)), core.sent)
        assertEquals("song", vm.uiState.value.playback.currentTrackId)
    }

    @Test
    fun theHeartOfASongKeptAsAFavoriteTakesItBack() = playing(isDiscovery = true) {
        shows("Keep", "Drop")
        decide(SongDecision.FAVORITE_AND_KEEP)
        shows("Remove from favorites", "1★ & Skip")

        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        shows("Add to favorites", "1★ & Skip")
        assertEquals(
            listOf(FfiOutboxMutation.Star("song", "pick-song"), FfiOutboxMutation.Unstar("song", null)),
            core.sent.map { if (it is FfiOutboxMutation.Unstar) it.copy(discoveryTrackId = null) else it },
        )
        waitFor("the app follows") { !song.isStarred && !song.isDiscovery }
    }

    @Test
    fun theHeartOfTheAppSendsWhatItShowed() = playing(isDiscovery = false) {
        shows("Add to favorites", "1★ & Skip")
        val shown = song
        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        shows("Remove from favorites", "1★ & Skip")

        vm.decisions.decide(shown, SongDecision.FAVORITE)
        settle()
        assertTrue("both presses ask for a favorite: ${core.sent}", core.sent.all { it is FfiOutboxMutation.Star })
        shows("Remove from favorites", "1★ & Skip")
    }

    @Test
    fun anAnswerFromBeforeTheDecisionDoesNotTakeItBack() {
        val slow = CompletableDeferred<Unit>()
        playing(isDiscovery = true, slow = slow) {
            shows("Keep", "Drop")
            decide(SongDecision.KEEP)
            shows("Add to favorites", "1★ & Skip")
            core.slow = null
            slow.complete(Unit)
            shows("Add to favorites", "1★ & Skip")
            assertFalse(song.isDiscovery)
        }
    }
}
