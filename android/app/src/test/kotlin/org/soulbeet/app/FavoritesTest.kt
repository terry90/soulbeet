package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import java.util.Collections
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.coroutines.ContinuationInterceptor
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.core.DeletionRefusal
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.HeartRefusal
import org.soulbeet.core.RatingRefusal
import org.soulbeet.core.RefusedDeletion
import org.soulbeet.core.RefusedHeart
import org.soulbeet.core.RefusedRating
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.SoulbeetMediaRepository

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en", application = Application::class)
class FavoritesTest {
    private val dispatcher = StandardTestDispatcher()
    private val store = ViewModelStore()
    private val songs = listOf("a", "b", "c").map { sampleTrack(it, "Song $it", "Artist").copy(starred = true) }

    private inner class Core(val stub: ConnectRemoteControlTest.StubCoreClient) : CoreClient by stub {
        var starred: suspend () -> List<FfiTrack> = { songs }
        var save: suspend () -> Unit = {}
        val refused = mutableListOf<RefusedHeart>()
        val undeleted = mutableListOf<RefusedDeletion>()
        val unsent = mutableListOf<RefusedRating>()
        val sent: MutableList<String> = Collections.synchronizedList(mutableListOf())
        val commands = LinkedBlockingQueue<FfiConnectCommand.LoadQueue>()
        var reads = 0
        val ahead = mutableSetOf<String>()
        val off = mutableSetOf<String>()
        var saved = listOf<String>()

        override suspend fun listOfflineTracks() = saved.map {
            FfiDownloadOutcome(it, "content://saved/$it", "flac", null, 1uL, true, null, 0L, 0L)
        }
        override suspend fun getTrack(trackId: String) = songs.find { it.id == trackId }?.copy(starred = trackId !in off)
        override suspend fun listStarredTracks() = starred().also { reads++ }
        override suspend fun takeHeartOffWithUndo(songId: String) {
            save()
            off += songId
            sent += "$songId waits"
        }
        override suspend fun sendHeart(songId: String) {
            sent += "$songId off"
        }
        override suspend fun drainOutbox(): FfiDrainReport {
            sent += "drain"
            return stub.drainOutbox()
        }
        override suspend fun drainOutboxLast() {
            sent += "last drain"
        }
        override suspend fun isHeartAhead(songId: String) = songId in ahead
        override suspend fun connectSendCommand(targetDeviceId: String, command: FfiConnectCommand) {
            if (command is FfiConnectCommand.LoadQueue) commands += command
        }
        override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long {
            save()
            return stub.enqueueMutation(mutation)
        }
        override suspend fun takeRefusedHearts() = refused.toList().also { refused.clear() }
        override suspend fun takeRefusedDeletions() = undeleted.toList().also { undeleted.clear() }
        override suspend fun takeRefusedRatings() = unsent.toList().also { unsent.clear() }
    }

    private val core = Core(ConnectRemoteControlTest.StubCoreClient(songs.associateBy { it.id }))

    @Before
    fun setUp() {
        Dispatchers.setMain(dispatcher)
        SoulbeetCoreProvider.clear()
        SoulbeetCoreProvider.install(core)
        SoulbeetApplication.setForegroundForTesting(true)
    }

    @After
    fun tearDown() {
        store.clear()
        SoulbeetApplication.setForegroundForTesting(false)
        SoulbeetCoreProvider.clear()
        SoulbeetMediaRepository.shared.reset()
        Dispatchers.resetMain()
    }

    private suspend fun viewModel(io: CoroutineDispatcher = dispatcher): MainViewModel {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
        vm.ioDispatcher = io
        vm.coreClientProvider = { core }
        vm.uiState.first { !it.isBooting }
        vm.refreshLibrarySnapshot()
        return vm
    }

    /** The deadline of Undo is read from the clock of the phone. */
    private fun TestScope.pass(ms: Long) {
        runCurrent()
        repeat((ms / 100).toInt()) {
            ShadowSystemClock.advanceBy(Duration.ofMillis(100))
            advanceTimeBy(100)
            runCurrent()
        }
    }

    /** What Undo let go is sent from the scope of the app, on a thread of its own. */
    private fun TestScope.assertSent(message: String, vararg expected: String) {
        for (attempt in 1..200) {
            if (core.sent.size >= expected.size) break
            Thread.sleep(10)
            runCurrent()
        }
        assertEquals(message, expected.toList(), core.sent)
    }

    private val MainViewModel.hearts get() = uiState.value.starredTracks.map { it.id }
    private val MainViewModel.quickPlay get() = uiState.value.recentTracks.map { it.id }

    @Test
    fun aListThatWasReadBeforeThePressDoesNotBringTheSongBack() = runTest(dispatcher) {
        val vm = viewModel()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        val (old, saved) = CompletableDeferred<Unit>() to CompletableDeferred<Unit>()
        core.starred = { old.await(); songs }
        core.save = { saved.await() }
        launch { vm.refreshLibrarySnapshot() }
        runCurrent()
        vm.toggleStarTrack("b", currentlyStarred = true)
        assertEquals("at once", listOf("a", "c"), vm.hearts)
        old.complete(Unit)
        runCurrent()
        assertEquals(listOf("a", "c"), vm.hearts)
        core.starred = { songs.filter { it.id != "b" } }
        saved.complete(Unit)
        runCurrent()
        assertEquals(listOf("a", "c"), vm.hearts)
    }

    @Test
    fun quickPressesAreSavedInTheirOrder() = runTest(dispatcher) {
        val vm = viewModel()
        val slow = ArrayDeque(listOf(CompletableDeferred<Unit>(), CompletableDeferred(Unit), CompletableDeferred(Unit)))
        val first = slow.first()
        core.save = { slow.removeFirst().await() }
        vm.toggleStarTrack("b", currentlyStarred = true)
        vm.toggleStarTrack("b", currentlyStarred = false)
        vm.toggleStarTrack("b", currentlyStarred = true)
        runCurrent()
        assertTrue(core.stub.enqueuedMutations.isEmpty())
        first.complete(Unit)
        runCurrent()
        assertEquals(
            listOf("Unstar", "Star", "Unstar"),
            core.stub.enqueuedMutations.map { it::class.simpleName },
        )
    }

    @Test
    fun aPressThatCannotBeSavedGoesBackToItsPlaceWithTheReason() = runTest(dispatcher) {
        val vm = viewModel()
        core.save = { error("disk full") }
        vm.toggleStarTrack("b", currentlyStarred = true)
        runCurrent()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        assertEquals(
            "Couldn’t remove “Song b” from favorites. It couldn’t be saved on this device.",
            vm.uiState.value.notice?.message,
        )
        assertTrue(vm.uiState.value.notice?.isError == true)
    }

    @Test
    fun undoPutsTheHeartBackInItsPlaceAndTheServerNeverHearsOfIt() = runTest(dispatcher) {
        val vm = viewModel()
        vm.takeOffFavorites(songs[1])
        assertEquals("at once", listOf("a", "c"), vm.hearts)
        pass(4_000)
        val offer = checkNotNull(vm.uiState.value.undoNotice)
        assertEquals(UndoMessage.Text(R.string.undo_unfavorited, "Song b"), offer.message)
        assertEquals(listOf("b waits"), core.sent)

        vm.undo(offer.key)
        advanceUntilIdle()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        assertEquals(listOf("b waits"), core.sent)
        // It meets the one that waits, so neither goes out.
        val back = core.stub.enqueuedMutations.single() as FfiOutboxMutation.Star
        assertEquals("b", back.songId)
    }

    @Test
    fun aHeartThatTakesASongOutOfQuickPlayCanBeUndone() = runTest(dispatcher) {
        val many = ('a'..'j').map { sampleTrack("$it", "Song $it", "Artist").copy(starred = true) }
        core.starred = { many }
        core.saved = listOf("b")
        val vm = viewModel()
        assertEquals(('a'..'h').map { "$it" }, vm.quickPlay)
        vm.toggleQuickPlayHeart(many[0])
        assertEquals("at once, and the next favorite comes in", ('b'..'i').map { "$it" }, vm.quickPlay)
        pass(4_000)
        val offer = checkNotNull(vm.uiState.value.undoNotice)
        assertEquals(UndoMessage.Text(R.string.undo_unfavorited, "Song a"), offer.message)
        vm.undo(offer.key)
        advanceUntilIdle()
        assertEquals(('a'..'h').map { "$it" }, vm.quickPlay)
        assertEquals("the server never hears of it", listOf("a waits"), core.sent)

        vm.toggleQuickPlayHeart(many[2])
        pass(5_000)
        assertSent("after five seconds", "a waits", "c waits", "c off")
    }

    @Test
    fun aSongThatIsSavedStaysInQuickPlayWithoutItsHeart() = runTest(dispatcher) {
        core.saved = listOf("b")
        val vm = viewModel()
        assertEquals(listOf("a", "b", "c"), vm.quickPlay)
        vm.toggleQuickPlayHeart(songs[1])
        runCurrent()
        assertEquals("among the saved ones", listOf("a", "c", "b"), vm.quickPlay)
        assertNull(vm.uiState.value.undoNotice)
        vm.toggleQuickPlayHeart(vm.uiState.value.recentTracks.last())
        runCurrent()
        assertNull(vm.uiState.value.undoNotice)
        assertEquals(listOf("Unstar", "Star"), core.stub.enqueuedMutations.map { it::class.simpleName })
    }

    @Test
    fun aHeartSetAgainInTheNotificationEndsTheUndo() = runTest(dispatcher) {
        val vm = viewModel()
        val player = SoulbeetMediaRepository.shared
        player.updateActiveTrack(
            trackId = "b", title = "Song b", artist = "Artist", album = "", coverArtId = null, durationMs = 200_000L,
            queueTrackIds = listOf("b"), currentIndex = 0, isPendingDiscovery = false, isStarred = true,
            userRating = 0, isOfflineCached = false, sourceLabel = null,
        )
        runCurrent()
        fun shows(starred: Boolean) {
            val song = checkNotNull(player.playbackState.value.toTrackActionContext())
            player.updateTrackContext(song.copy(isStarred = starred))
            runCurrent()
        }
        vm.takeOffFavorites(songs[1])
        runCurrent()
        assertFalse(player.playbackState.value.isStarred)
        shows(true)
        assertEquals("only shown, and not set", listOf("a", "c"), vm.hearts)
        assertEquals("b", vm.uiState.value.undoNotice?.key?.substringAfter(':'))
        shows(false)

        val read = CompletableDeferred<Unit>()
        core.starred = { read.await(); songs - songs[1] }
        launch { vm.refreshLibrarySnapshot() }
        runCurrent()
        core.off -= "b"
        shows(true)
        assertNull(vm.uiState.value.undoNotice)
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        assertEquals(listOf("a", "b", "c"), vm.quickPlay)
        read.complete(Unit)
        runCurrent()
        assertEquals("the read began before", listOf("a", "b", "c"), vm.hearts)
        pass(6_000)
        assertEquals("nothing goes out from here", listOf("b waits"), core.sent)
        assertTrue(core.stub.enqueuedMutations.isEmpty())
    }

    @Test
    fun aHeartTakenOffTheListIsSentWhenUndoIsOver() = runTest(dispatcher) {
        val vm = viewModel()
        vm.takeOffFavorites(songs[1])
        pass(1_000)
        vm.takeOffFavorites(songs[0])
        assertEquals(listOf("c"), vm.hearts)
        pass(3_900)
        assertEquals(listOf("b waits", "a waits"), core.sent)
        pass(1_000)
        assertSent("each has its own five seconds", "b waits", "a waits", "b off")
        pass(1_000)
        assertSent("", "b waits", "a waits", "b off", "a off")
        assertTrue(core.stub.enqueuedMutations.isEmpty())
        assertNull(vm.uiState.value.undoNotice)
    }

    @Test
    fun aNewPressOnTheHeartEndsTheUndo() = runTest(dispatcher) {
        val vm = viewModel()
        vm.takeOffFavorites(songs[1])
        runCurrent()
        vm.toggleStarTrack("b", currentlyStarred = false)
        runCurrent()
        assertNull(vm.uiState.value.undoNotice)
        pass(6_000)
        assertEquals(listOf("b waits"), core.sent)
        assertEquals("b", vm.hearts.first())
        assertEquals("Star", core.stub.enqueuedMutations.single()::class.simpleName)
    }

    @Test
    fun aHeartThatCannotBeTakenOffComesBackAndOffersNoUndo() = runTest(dispatcher) {
        val vm = viewModel()
        core.save = { error("disk full") }
        vm.takeOffFavorites(songs[1])
        runCurrent()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        assertNull(vm.uiState.value.undoNotice)
        assertTrue(vm.uiState.value.notice?.isError == true)
    }

    /** In real time, because an open Undo is handed over on a real thread. */
    @Test
    fun signingOutSendsTheHeartsThatWaitForUndo() = runBlocking {
        Dispatchers.setMain(coroutineContext[ContinuationInterceptor] as CoroutineDispatcher)
        val vm = viewModel(Dispatchers.IO)
        core.save = { delay(300) }
        vm.takeOffFavorites(songs[1])
        vm.disconnectSession()
        vm.disconnectSessionJob?.join()
        assertEquals("nothing is sent before the press is saved", "b waits", core.sent.first())
        assertEquals(setOf("b off", "last drain"), core.sent.drop(1).toSet())
        assertEquals(3, core.sent.size)
    }

    @Test
    fun signingOutSendsTheHeartsThatWaitForUndoAndNeverAOneStar() = runTest(dispatcher) {
        core.stub.oneStarKnown = true
        val vm = viewModel()
        vm.takeOffFavorites(songs[1])
        playInPlayer("c", "Song c", rating = 4)
        runCurrent()
        vm.rateTrack("c", 1)
        runCurrent()
        assertEquals(setOf("c"), vm.uiState.value.waitingOneStars)
        vm.disconnectSession()
        vm.disconnectSessionJob?.join()
        pass(6_000)
        assertTrue("b off" in core.sent)
        assertEquals(emptyList<FfiOutboxMutation>(), core.stub.enqueuedMutations.filterIsInstance<FfiOutboxMutation.Rate>())
    }

    @Test
    fun aOneStarThatWaitsForUndoIsStoredOnceWhenTheAppCloses() = runTest(dispatcher) {
        core.stub.oneStarKnown = true
        val vm = viewModel()
        playInPlayer("c", "Song c", rating = 4)
        runCurrent()
        vm.rateTrack("c", 1)
        runCurrent()
        assertEquals(emptyList<FfiOutboxMutation>(), core.stub.enqueuedMutations)
        store.clear()
        for (attempt in 1..200) {
            runCurrent()
            if (core.stub.enqueuedMutations.isNotEmpty()) break
            Thread.sleep(10)
        }
        pass(6_000)
        val stored = core.stub.enqueuedMutations.single() as FfiOutboxMutation.Rate
        assertEquals("c" to 1, stored.songId to stored.rating.toInt())
    }

    @Test
    fun playAllShuffleAndAPressedSongLeaveOutWhatWaitsForUndo() = runTest(dispatcher) {
        val vm = viewModel()
        val kitchen = FfiConnectDevice("kitchen", "Kitchen", FfiDevicePlatform.WEB, true, 1L, null)
        vm.onConnectStateUpdated(FfiConnectState(true, listOf(kitchen), "kitchen", emptyMap()))
        vm.selectRemoteDeviceToControl("kitchen")
        fun played(play: () -> Unit): FfiConnectCommand.LoadQueue? {
            play()
            runCurrent()
            return core.commands.poll(2, TimeUnit.SECONDS)
        }
        for (mode in listOf(PendingDropMode.DropDiscovery, PendingDropMode.DeleteFromLibrary)) {
            vm.updateUiStateForTest { it.copy(removals = listOf(PendingDropAction("a", "Song a", null, mode))) }
            assertEquals(listOf("b", "c"), played { vm.playAllStarredTracks("Favorites") }?.songIds)
            assertEquals(setOf("b", "c"), played { vm.playShuffledStarredTracks("Favorites") }?.songIds?.toSet())
            val pressed = played { vm.playStarredTrack("c", "Favorites") }
            assertEquals(listOf("b", "c") to 1u, pressed?.let { it.songIds to it.startIndex })
        }
        vm.updateUiStateForTest { it.copy(removals = emptyList()) }
        vm.takeOffFavorites(songs[1])
        assertEquals(listOf("a", "c"), played { vm.playAllStarredTracks("Favorites") }?.songIds)
        assertEquals(1u, played { vm.playStarredTrack("c", "Favorites") }?.startIndex)
    }

    @Test
    fun aPressDoesNotReadTheWholeLibraryAgain() = runTest(dispatcher) {
        val vm = viewModel()
        val before = core.reads
        vm.toggleStarTrack("b", currentlyStarred = true)
        vm.takeOffFavorites(songs[0])
        runCurrent()
        assertEquals(listOf("c"), vm.hearts)
        assertEquals(before, core.reads)
    }

    @Test
    fun aReadThatBeganBeforeThePressWasSavedIsShownWithIt() = runTest(dispatcher) {
        val vm = viewModel()
        val old = CompletableDeferred<Unit>()
        core.starred = { old.await(); songs }
        launch { vm.refreshLibrarySnapshot() }
        runCurrent()
        vm.toggleStarTrack("b", currentlyStarred = true)
        runCurrent()
        assertEquals("Unstar", core.stub.enqueuedMutations.single()::class.simpleName)
        old.complete(Unit)
        runCurrent()
        assertEquals(listOf("a", "c"), vm.hearts)
    }

    @Test
    fun aMessageAboutAnOlderPressDoesNotTurnTheHeartBack() = runTest(dispatcher) {
        val vm = viewModel()
        fun says(starred: Boolean) = vm.applyRemoteCurationPatch(
            FfiCurationPatch(songId = "b", starred = starred, rating = null, dropped = null, kept = null),
        )
        core.ahead += "b"
        vm.toggleStarTrack("b", currentlyStarred = true)
        runCurrent()
        says(starred = true)
        runCurrent()
        assertEquals(listOf("a", "c"), vm.hearts)
        core.ahead.clear()
        says(starred = true)
        runCurrent()
        assertEquals(setOf("a", "b", "c"), vm.hearts.toSet())
    }

    @Test
    fun aPlaylistCalledFavoritesOpensAsThatPlaylist() = runTest(dispatcher) {
        val vm = viewModel()
        val mine = FfiPlaylist(
            id = "mine", name = "Favorites", comment = null, owner = null, songCount = 3L, durationSecs = 600L,
            coverArtId = null, isSmart = false, kind = "user", slug = null, changedAt = null,
            offlinePriority = false, updatedAt = 1L,
        )
        for ((origin, category) in listOf(
            PlaybackOrigin.Playlist("mine") to LibraryCategory.PLAYLISTS,
            PlaybackOrigin.NonMix to LibraryCategory.STARRED,
        )) {
            vm.updateUiStateForTest {
                it.copy(
                    libraryCategory = LibraryCategory.TRACKS,
                    playlists = listOf(mine),
                    playbackOrigin = origin,
                    playback = it.playback.copy(currentTrackId = "a", sourceLabel = "Favorites"),
                )
            }
            vm.navigateFromNowPlayingSource()
            assertEquals(category, vm.uiState.value.libraryCategory)
        }
    }

    @Test
    fun severalRefusedHeartsAreOneNoticeThatStaysLongEnoughToRead() = runTest(dispatcher) {
        val vm = viewModel()
        core.refused += RefusedHeart("a", "Song a", starred = false, reason = HeartRefusal.GONE)
        core.refused += RefusedHeart("b", "Song b", starred = false, reason = HeartRefusal.GONE)
        vm.refreshLibrarySnapshot()
        val both = "Couldn’t change 2 favorites. They are no longer in your library."
        assertEquals(both, vm.uiState.value.notice?.message)

        val title = "Symphony No. 6 in B Minor, Op. 74 “Pathétique”: I. Adagio"
        core.refused += RefusedHeart("c", title, starred = false, reason = HeartRefusal.GONE)
        vm.refreshLibrarySnapshot()
        val said = "Couldn’t remove “$title” from favorites. It is no longer in your library."
        assertEquals(said, vm.uiState.value.notice?.message)
        advanceTimeBy(said.length * 55L - 100)
        assertEquals("long enough to read", said, vm.uiState.value.notice?.message)
        advanceTimeBy(200)
        assertNull(vm.uiState.value.notice)
    }

    @Test
    fun aSongTheServerCouldNotDeleteIsBackWithTheReason() = runTest(dispatcher) {
        core.starred = { songs.drop(1) }
        val vm = viewModel()
        assertEquals(listOf("b", "c"), vm.hearts)
        fun kept(id: String, reason: DeletionRefusal) = RefusedDeletion(id, "Song $id", reason)
        core.starred = { songs }
        core.undeleted += kept("a", DeletionRefusal.NOT_REMOVED)
        vm.refreshLibrarySnapshot()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        assertEquals("Not deleted. Could not remove the file from disk. (Song a)", vm.uiState.value.notice?.message)
        assertTrue(vm.uiState.value.notice?.isError == true)

        core.undeleted += listOf(kept("a", DeletionRefusal.NOT_REMOVED), kept("b", DeletionRefusal.UNSENT))
        vm.refreshLibrarySnapshot()
        assertEquals("Couldn’t delete 2 songs: Your server didn’t accept the change.", vm.uiState.value.notice?.message)
    }

    @Test
    fun aStarThatWaitedLeavesTheNewerRatingAndSaysSoOnce() = runTest(dispatcher) {
        fun kept(id: String, reason: RatingRefusal) = RefusedRating(id, "Song $id", 1.toUByte(), 5.toUByte(), reason)
        fun MainViewModel.stars() = uiState.value.starredTracks.first { it.id == "a" }.userRating?.toInt()
        val vm = viewModel()
        vm.rateTrack("a", 2)
        assertEquals(2, vm.stars())
        core.unsent += kept("a", RatingRefusal.NEWER)
        vm.showRefusedChanges(core)
        assertEquals(5, vm.stars())
        assertEquals(
            "“Song a” got a newer rating elsewhere, and that one was kept.",
            vm.uiState.value.notice?.message,
        )
        vm.dismissNotice()
        vm.showRefusedChanges(core)
        assertNull("once is enough", vm.uiState.value.notice)

        core.unsent += kept("b", RatingRefusal.UNSURE)
        vm.showRefusedChanges(core)
        assertEquals(
            "One star given earlier to “Song b” wasn’t sent, because its file could be deleted for it.",
            vm.uiState.value.notice?.message,
        )
        core.unsent += listOf(kept("b", RatingRefusal.UNSURE), kept("c", RatingRefusal.NEWER))
        vm.showRefusedChanges(core)
        assertEquals(
            "2 older ratings weren’t sent. The songs keep the ones they have.",
            vm.uiState.value.notice?.message,
        )
    }

    @Test
    fun aHeartTheServerRefusesGoesBackWithTheReasonOnce() = runTest(dispatcher) {
        val vm = viewModel()
        core.starred = { songs.drop(1) }
        core.refused += RefusedHeart("a", "Song a", starred = true, reason = HeartRefusal.GONE)
        vm.refreshLibrarySnapshot()
        assertEquals(listOf("b", "c"), vm.hearts)
        assertEquals(
            "Couldn’t add “Song a” to favorites. It is no longer in your library.",
            vm.uiState.value.notice?.message,
        )
    }

    @Test
    fun aReadThatFailsKeepsTheSongsAndSaysSo() = runTest(dispatcher) {
        val vm = viewModel()
        assertFalse(vm.uiState.value.favoritesFailed)
        core.starred = { error("locked") }
        vm.refreshLibrarySnapshot()
        assertEquals(listOf("a", "b", "c"), vm.hearts)
        assertTrue(vm.uiState.value.favoritesFailed)
        core.starred = { emptyList() }
        vm.refreshLibrarySnapshot()
        assertEquals(NoFavorites.NONE, vm.uiState.value.noFavorites())
    }

    @Test
    fun noSongIsCalledMissingBeforeTheServerSaidSo() {
        val loaded = AppUiState(hasLoadedLibrarySnapshot = true)
        fun why(state: AppUiState = loaded, status: FavoritesStatus) = state.copy(favorites = status).noFavorites()
        val none = FavoritesStatus(linked = true, known = true)
        assertEquals(NoFavorites.LOADING, why(AppUiState(), none))
        assertEquals(NoFavorites.LOADING, why(loaded.copy(isCompletingInitialSync = true), none))
        assertEquals(NoFavorites.LOADING, why(status = FavoritesStatus()))
        assertEquals(NoFavorites.LOADING, why(status = FavoritesStatus(linked = true)))
        assertEquals(NoFavorites.UNLINKED, why(status = FavoritesStatus(linked = false, outdated = true)))
        assertEquals(NoFavorites.FAILED, why(status = none.copy(outdated = true)))
        assertEquals(NoFavorites.NONE, why(status = none))
        val offline = loaded.copy(config = PersistedAppConfig(offlineOnly = true))
        assertEquals(NoFavorites.OFFLINE, why(offline, none))
    }

    @Test
    fun aQueueSavedUnderAnOldNameStillOpensTheFavorites() {
        for (name in listOf("Starred", "Starred Favorites", "Favorites", "Favoriten", "favoris", "Favoritos", " Избранное ")) {
            assertTrue(name, isFavoritesName(name))
        }
        for (name in listOf("", "Favorites of 2026", "Cached")) assertFalse(name, isFavoritesName(name))
    }
}
