package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.core.FfiSearchResults

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class LeavingSongsTest {
    private val songs = queueState(listOf("Lantern", "Frame", "Wisteria"), playing = 0).queueTracks

    private fun showing(vararg removals: PendingDropAction) = AppUiState(
        queueTracks = songs,
        libraryTracks = songs,
        starredTracks = songs,
        recentTracks = songs,
        offlineTracks = songs,
        searchResults = FfiSearchResults("a", false, 1u, songs, emptyList(), emptyList(), emptyList(), emptyList(), emptyList(), null, false),
        selectedContainer = ContainerDetailUi(
            id = "night",
            kind = ContainerKind.ALBUM,
            title = "Night Garden",
            subtitle = "Hollow Pines",
            coverArtId = null,
            pinTarget = null,
            isPinned = false,
            tracks = songs,
            artistTopTracks = songs,
        ),
        removals = removals.toList(),
    ).withoutLeavingSongs()

    private fun lists(state: AppUiState) = listOf(
        state.libraryTracks,
        state.starredTracks,
        state.recentTracks,
        state.offlineTracks,
        checkNotNull(state.searchResults).localTracks,
        checkNotNull(state.selectedContainer).tracks,
        checkNotNull(state.selectedContainer).artistTopTracks,
    ).map { list -> list.map { it.title } }.distinct()

    @Test
    fun aDropOrDeletionLeavesEveryListButNotTheQueue() {
        for (mode in listOf(PendingDropMode.DropDiscovery, PendingDropMode.DeleteFromLibrary)) {
            val state = showing(PendingDropAction("frame", "Frame", null, mode))
            assertEquals(listOf(listOf("Lantern", "Wisteria")), lists(state))
            assertEquals(3, state.queueTracks.size)
        }
    }

    @Test
    fun aLeavingSongDoesNotStartToPlay() {
        fun playing(mode: PendingDropMode) =
            AppUiState(removals = listOf(PendingDropAction("frame", "Frame", null, mode))).staying(songs).map { it.title }
        assertEquals(listOf("Lantern", "Wisteria"), playing(PendingDropMode.DeleteFromLibrary))
        assertEquals(listOf("Lantern", "Frame", "Wisteria"), playing(PendingDropMode.UnstarAndHide))
    }

    @Test
    fun aSongThatIsOnlyHiddenStays() {
        val state = showing(PendingDropAction("frame", "Frame", null, PendingDropMode.UnstarAndHide))
        assertEquals(listOf(listOf("Lantern", "Frame", "Wisteria")), lists(state))
    }
}
