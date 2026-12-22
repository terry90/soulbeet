package org.soulbeet.app

import org.soulbeet.core.FfiTrack

/** What the screens show: no list has a song whose Drop or deletion can still be undone or is on its way. */
internal fun AppUiState.withoutLeavingSongs(): AppUiState {
    val leaving = removals.filter { it.leavesLists }.flatMapTo(mutableSetOf()) { it.ids }
    if (leaving.isEmpty()) return this
    fun List<FfiTrack>.staying() = filterNot { it.id in leaving }
    return copy(
        triageDeck = triageDeck.filterNot { it.discovery.id in leaving || it.discovery.songId in leaving },
        discoveryTracks = discoveryTracks.filterNot { it.id in leaving || it.songId in leaving },
        recentTracks = recentTracks.staying(),
        libraryTracks = libraryTracks.staying(),
        starredTracks = starredTracks.staying(),
        offlineTracks = offlineTracks.staying(),
        searchResults = searchResults?.let { it.copy(localTracks = it.localTracks.staying()) },
        selectedContainer = selectedContainer?.let {
            it.copy(tracks = it.tracks.staying(), artistTopTracks = it.artistTopTracks.staying())
        },
        selectedMixDetail = selectedMixDetail?.let { it.copy(tracks = it.tracks.staying()) },
        inlineMixPreview = inlineMixPreview?.let { it.copy(tracks = it.tracks.staying()) },
    )
}
