package org.soulbeet.app

import android.app.Application
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.core.DeletionRefusal
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.RefusedDeletion
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SoulbeetMediaRepository

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class DropCleanupViewModelTest {

    private val testDispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(testDispatcher)

    private fun newViewModel(): Pair<MainViewModel, ConnectRemoteControlTest.StubCoreClient> {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val vm = models.own(MainViewModel(app))
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        vm.coreClientProvider = { core }
        vm.ioDispatcher = testDispatcher
        return vm to core
    }

    @Test
    fun applyRemoteCurationPatchDropPurgesUpcomingQueueAndDeletesLocalCache() = runTest(testDispatcher) {
        val (vm, core) = newViewModel()
        val repo = SoulbeetMediaRepository()
        vm.mediaRepository = repo
        val removedUpcoming = mutableListOf<String>()
        val removedAll = mutableListOf<String>()
        vm.removeUpcomingTrackFromQueueAction = { removedUpcoming.add(it) }
        vm.removeTrackFromQueueAction = { removedAll.add(it) }

        vm.applyRemoteCurationPatch(
            FfiCurationPatch(
                songId = "song-remote-drop",
                starred = false,
                rating = null,
                dropped = true,
                kept = null,
            ),
        )
        advanceUntilIdle()

        assertEquals(listOf("song-remote-drop"), removedUpcoming)
        assertTrue("Cross-device drop must not abruptly remove active slot", removedAll.isEmpty())
        assertEquals(listOf("song-remote-drop"), core.deletedTrackIds)
        assertEquals(setOf("song-remote-drop"), repo.goneSongIds.value)
    }

    @Test
    fun aSongIsGoneForTheQueueThatWaitsWhenUndoIsOverAndNotBefore() = runTest(testDispatcher) {
        for (mode in PendingDropMode.entries) {
            val (vm, _) = newViewModel()
            val repo = SoulbeetMediaRepository()
            vm.mediaRepository = repo
            vm.queueCuts = FakeQueueCuts()
            val left = mutableListOf<String>()
            vm.removeTrackFromQueueAction = { left.add(it) }

            vm.confirmGuardedRemoval(asked("undone", mode))
            runCurrent()
            vm.undo(checkNotNull(vm.uiState.value.undoNotice).key)
            vm.confirmGuardedRemoval(asked("gone", mode))
            advanceTimeBy(4_900)
            assertEquals(mode.name, emptySet<String>(), repo.goneSongIds.value)

            advanceUntilIdle()
            waitUntil { vm.uiState.value.removals.isEmpty() }
            val gone = if (mode == PendingDropMode.UnstarAndHide) emptyList() else listOf("gone")
            assertEquals(mode.name, gone.toSet(), repo.goneSongIds.value)
            assertEquals("$mode also leaves a queue that came back meanwhile", gone, left)
        }
    }

    @Test
    fun theSongsOfADeletedAlbumAreGoneForTheQueueThatWaits() = runTest(testDispatcher) {
        val (vm, _) = newViewModel()
        val repo = SoulbeetMediaRepository()
        vm.mediaRepository = repo
        vm.removeTrackFromQueueAction = {}
        vm.purgeAlbumDeletionFromQueue(listOf("deleted"), protectedSongIds = setOf("hidden"))
        assertEquals("a hidden song stays", setOf("deleted"), repo.goneSongIds.value)
    }

    @Test
    fun aPickWithoutAnyIdSaysThatItIsNotReady() = runTest(testDispatcher) {
        val (vm, core) = newViewModel()
        for (decision in listOf(SongDecision.DROP, SongDecision.KEEP, SongDecision.FAVORITE_AND_KEEP)) {
            vm.decisions.decide(DecisionSong(trackId = "", title = "Song", isDiscovery = true), decision)
            assertEquals("This pick isn't ready yet.", vm.uiState.value.notice?.message)
            assertNull(vm.uiState.value.undoNotice)
            advanceUntilIdle()
            assertNull(vm.uiState.value.notice)
        }
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
    }

    @Test
    fun confirmGuardedRemovalPurgesTrackFromQueueForBothLibraryAndDiscovery() = runTest(testDispatcher) {
        val (vm, _) = newViewModel()
        val cuts = FakeQueueCuts()
        vm.queueCuts = cuts

        vm.confirmGuardedRemoval(
            DeleteGuardPreviewUi(
                songId = "lib-queued-1",
                trackTitle = "Library Song",
                trackArtist = "Artist",
                isPendingDiscovery = false,
                discoveryTrackId = null,
                canDelete = true,
                soleOwner = true,
                otherListeners = emptyList(),
                ownPlaylists = emptyList(),
                blockReason = null,
            ),
        )
        vm.confirmGuardedRemoval(
            DeleteGuardPreviewUi(
                songId = "disc-queued-2",
                trackTitle = "Discovery Song",
                trackArtist = "Artist",
                isPendingDiscovery = true,
                discoveryTrackId = "dt-2",
                canDelete = true,
                soleOwner = true,
                otherListeners = emptyList(),
                ownPlaylists = emptyList(),
                blockReason = null,
            ),
        )

        assertEquals(listOf("lib-queued-1", "disc-queued-2"), cuts.copies)
    }

    @Test
    fun commitDropMutationRemovesQueueForBothModesAndPreservesDiscoveryTombstone() = runTest(testDispatcher) {
        val (vm, core) = newViewModel()
        val removedAll = mutableListOf<String>()
        vm.removeTrackFromQueueAction = { removedAll.add(it) }

        vm.commitDropMutation(
            PendingDropAction(
                trackId = "disc-song-1",
                title = "Discovery Track",
                discoveryTrackId = "dt-1",
                mode = PendingDropMode.DropDiscovery,
            ),
        )
        vm.commitDropMutation(
            PendingDropAction(
                trackId = "lib-song-2",
                title = "Library Track",
                discoveryTrackId = null,
                mode = PendingDropMode.DeleteFromLibrary,
            ),
        )
        advanceUntilIdle()

        assertEquals(listOf("disc-song-1", "lib-song-2"), removedAll)
        assertEquals(
            listOf(
                FfiOutboxMutation.Drop(
                    songId = "disc-song-1",
                    discoveryTrackId = "dt-1",
                    confirmDelete = false,
                ),
                FfiOutboxMutation.Drop(
                    songId = "lib-song-2",
                    discoveryTrackId = null,
                    confirmDelete = true,
                ),
            ),
            core.enqueuedMutations,
        )
        // OutboxMutation.Drop deletes the song here, too. A second time could hit one that the
        // server refused to delete and that is back.
        assertEquals(emptyList<String>(), core.deletedTrackIds)
    }

    @Test
    fun pendingDropTracksAreExcludedDuringUndoWindowAndClearedOnUndoOrCommit() = runTest(testDispatcher) {
        val (vm, _) = newViewModel()
        val repo = SoulbeetMediaRepository()
        vm.mediaRepository = repo
        val seenPendingDuringQueueRemoval = mutableListOf<Set<String>>()
        val cuts = FakeQueueCuts { seenPendingDuringQueueRemoval.add(repo.pendingDropTrackIds.value) }
        vm.queueCuts = cuts

        vm.dropDiscoveryTrackWithUndo(
            trackId = "disc-undo-1",
            title = "Preview Song",
            discoveryTrackId = "dt-undo-1",
        )
        // Must already be registered BEFORE queue removal so immediate Endless refill cannot re-add it.
        assertEquals(listOf(setOf("disc-undo-1")), seenPendingDuringQueueRemoval)
        assertTrue(repo.pendingDropTrackIds.value.contains("disc-undo-1"))

        runCurrent()
        vm.undo(checkNotNull(vm.uiState.value.undoNotice).key)
        assertFalse(repo.pendingDropTrackIds.value.contains("disc-undo-1"))
        assertEquals(listOf("removal:disc-undo-1"), cuts.restored)

        // Staging guarded library removal registers track ID and commitDropMutation clears it after commit.
        vm.confirmGuardedRemoval(
            DeleteGuardPreviewUi(
                songId = "lib-undo-2",
                trackTitle = "Library Track",
                trackArtist = "Artist",
                isPendingDiscovery = false,
                discoveryTrackId = null,
                canDelete = true,
                soleOwner = true,
                otherListeners = emptyList(),
                ownPlaylists = emptyList(),
                blockReason = null,
            ),
        )
        assertTrue(repo.pendingDropTrackIds.value.contains("lib-undo-2"))

        // Undo clears pending timer first, then simulate commit clearing a staged ID.
        runCurrent()
        vm.undo(checkNotNull(vm.uiState.value.undoNotice).key)
        repo.addPendingDropTrackId("lib-undo-2")
        vm.commitDropMutation(
            PendingDropAction(
                trackId = "lib-undo-2",
                title = "Library Track",
                discoveryTrackId = null,
                mode = PendingDropMode.DeleteFromLibrary,
            ),
        )
        advanceUntilIdle()
        assertFalse(repo.pendingDropTrackIds.value.contains("lib-undo-2"))
    }

    @Test
    fun aDeletedAlbumLeavesTheControlledDeviceFromItsLastRowOnAndTheQueueHere() =
        runTest(testDispatcher) {
            val (vm, _) = newViewModel()
            val localRemoved = mutableListOf<String>()
            var localSkipped = false
            val remoteCommands = mutableListOf<FfiConnectCommand>()
            vm.removeTrackFromQueueAction = { localRemoved.add(it) }
            vm.skipNextAction = { localSkipped = true }
            vm.remoteCommandSender = { remoteCommands.add(it) }

            val remoteSnap = FfiPlaybackSnapshot(
                songId = "alb-protected-1",
                title = "Protected Song",
                artist = "Artist",
                album = "Album",
                coverArtId = null,
                isPlaying = true,
                positionMs = 10_000uL,
                durationMs = 180_000uL,
                queueSongIds = listOf("other-0", "alb-del-1", "alb-protected-1", "alb-del-2", "alb-del-1"),
                queueEndless = emptyList(),
                queueIndex = 2u,
                queueWindowStart = 10u,
                volume = 0.8f,
                isPendingDiscovery = false,
                updatedAtUnix = 1_000L,
                updatedAtMs = 1_000_000L,
                shuffle = false,
                repeatMode = FfiConnectRepeatMode.OFF,
                muted = false,
                queueTracks = listOf(
                    FfiConnectQueueItem("other-0", "Other", "A", "Album", null, 180_000uL),
                    FfiConnectQueueItem("alb-del-1", "Del 1", "A", "Album", null, 180_000uL),
                    FfiConnectQueueItem("alb-protected-1", "Prot", "A", "Album", null, 180_000uL),
                    FfiConnectQueueItem("alb-del-2", "Del 2", "A", "Album", null, 180_000uL),
                    FfiConnectQueueItem("alb-del-1", "Del 1 Dup", "A", "Album", null, 180_000uL),
                ),
                queueTracksOffset = 10u,
                endless = true,
            )
            val remoteDevice = FfiConnectDevice(
                deviceId = "desktop-remote",
                name = "Studio Mac",
                platform = FfiDevicePlatform.DESKTOP,
                isActive = true,
                lastSeenUnix = 1_000L,
                snapshot = remoteSnap,
            )
            vm.onConnectStateUpdated(
                FfiConnectState(
                    connected = true,
                    activeDeviceId = "desktop-remote",
                    devices = listOf(remoteDevice),
                    snapshots = mapOf("desktop-remote" to remoteSnap),
                ),
            )
            vm.selectRemoteDeviceToControl("desktop-remote")
            assertTrue("ViewModel should enter remote control mode", vm.uiState.value.isRemoteControlling)

            vm.purgeAlbumDeletionFromQueue(
                deletedSongIds = listOf("alb-del-1", "alb-del-2"),
                protectedSongIds = setOf("alb-protected-1"),
            )

            assertEquals("the hidden song stays here", listOf("alb-del-1", "alb-del-2"), localRemoved)
            assertFalse("Local player must not skip when controlling remote device", localSkipped)
            assertEquals(
                listOf(
                    FfiConnectCommand.RemoveFromQueue(index = 14u, songId = "alb-del-1"),
                    FfiConnectCommand.RemoveFromQueue(index = 13u, songId = "alb-del-2"),
                    FfiConnectCommand.RemoveFromQueue(index = 11u, songId = "alb-del-1"),
                    FfiConnectCommand.Next,
                ),
                remoteCommands,
            )
        }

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

    @Test
    fun aSongThatWaitsForUndoCannotBeRemovedAgain() = runTest(testDispatcher) {
        val (vm, core) = newViewModel()
        val cuts = FakeQueueCuts()
        vm.queueCuts = cuts
        for (mode in PendingDropMode.entries) {
            vm.confirmGuardedRemoval(asked("song-${mode.name}", mode))
            advanceTimeBy(2_000)
            for (again in PendingDropMode.entries) vm.confirmGuardedRemoval(asked("song-${mode.name}", again))
            vm.dropDiscoveryTrackWithUndo("song-${mode.name}", "Again")
            runCurrent()
            assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
            assertEquals("song-${mode.name}", cuts.copies.single())

            vm.undo(checkNotNull(vm.uiState.value.undoNotice).key)
            runCurrent()
            assertNull(vm.uiState.value.undoNotice)
            cuts.copies.clear()
        }
        advanceUntilIdle()
        assertEquals(emptyList<FfiOutboxMutation>(), core.enqueuedMutations)
    }

    @Test
    fun aDeletionKeepsItsFiveSecondsWhateverFollows() = runTest(testDispatcher) {
        val (vm, core) = newViewModel()
        vm.queueCuts = FakeQueueCuts()
        vm.confirmGuardedRemoval(asked("first", PendingDropMode.DeleteFromLibrary))
        advanceTimeBy(1_000)
        vm.confirmGuardedRemoval(asked("second", PendingDropMode.DeleteFromLibrary))
        vm.dropDiscoveryTrackWithUndo("third", "Third", "d3")
        advanceTimeBy(1_000)
        vm.dropDiscoveryTrackWithUndo("fourth", "Fourth", "d4")
        settle(::runCurrent) { core.enqueuedMutations.isNotEmpty() }
        advanceTimeBy(1_000)
        assertEquals("only the older Drop is sent early", listOf("third"), core.enqueuedMutations.map(::songOf))

        vm.undo("removal:first")
        settle(::advanceUntilIdle) { vm.uiState.value.removals.isEmpty() }
        assertEquals(setOf("third", "second", "fourth"), core.enqueuedMutations.map(::songOf).toSet())
    }

    @Test
    fun undoSaysWhereTheSongIsWhenItsQueueIsGone() = runTest(testDispatcher) {
        val (vm, _) = newViewModel()
        val cuts = FakeQueueCuts()
        vm.queueCuts = cuts
        vm.dropDiscoveryTrackWithUndo("a", "Quiet Antenna", "d1")
        vm.undo("removal:a")
        assertEquals("Restored “Quiet Antenna”", vm.uiState.value.notice?.message)

        vm.dropDiscoveryTrackWithUndo("a", "Quiet Antenna", "d1")
        cuts.openCuts.value = emptySet()
        vm.undo("removal:a")
        assertEquals("“Quiet Antenna” is back in Discover", vm.uiState.value.notice?.message)
    }

    @Test
    fun aRefusedDeletionPutsTheSongBackIntoTheQueue() = runTest(testDispatcher) {
        val (vm, core) = newViewModel()
        val repo = SoulbeetMediaRepository()
        vm.mediaRepository = repo
        val cuts = FakeQueueCuts()
        vm.queueCuts = cuts
        val refused = object : CoreClient by core {
            private var isTold = false
            override suspend fun takeRefusedDeletions(): List<RefusedDeletion> {
                val isSent = core.enqueuedMutations.any { songOf(it) == "kept" }
                if (!isSent || isTold) return emptyList()
                isTold = true
                return listOf(RefusedDeletion("kept", "kept", DeletionRefusal.REFUSED))
            }
        }
        vm.coreClientProvider = { refused }
        vm.confirmGuardedRemoval(asked("gone", PendingDropMode.DeleteFromLibrary))
        vm.confirmGuardedRemoval(asked("kept", PendingDropMode.DeleteFromLibrary))
        settle(::advanceUntilIdle) { vm.uiState.value.removals.isEmpty() }
        assertTrue(vm.uiState.value.removals.isEmpty())
        assertEquals(setOf("gone", "kept"), core.enqueuedMutations.map(::songOf).toSet())
        assertEquals(listOf("removal:kept"), cuts.restored)
        assertEquals(emptySet<String>(), cuts.openCuts.value)
        assertEquals("it is in the queue behind New picks again", setOf("gone"), repo.goneSongIds.value)
    }

    /** Waits until [count] songs were sent. */
    private fun TestScope.songsSent(core: ConnectRemoteControlTest.StubCoreClient, count: Int): List<String> {
        waitUntil { core.enqueuedMutations.size >= count }
        return core.enqueuedMutations.map(::songOf)
    }

    /** A commit starts on a real thread, outside the test scheduler. */
    private fun TestScope.waitUntil(condition: () -> Boolean) {
        val end = System.nanoTime() + 5_000_000_000
        runCurrent()
        while (!condition() && System.nanoTime() < end) {
            Thread.sleep(5)
            runCurrent()
        }
    }

    /** The end of a removal runs partly on a thread of the app, which the clock of the test does not wait for. */
    private fun settle(run: () -> Unit, done: () -> Boolean) {
        val end = System.nanoTime() + 5_000_000_000
        while (!done() && System.nanoTime() < end) {
            run()
            Thread.sleep(5)
        }
    }

    private fun songOf(mutation: FfiOutboxMutation) = (mutation as FfiOutboxMutation.Drop).songId
}
