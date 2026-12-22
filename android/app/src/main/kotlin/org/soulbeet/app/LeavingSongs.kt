package org.soulbeet.app

import org.soulbeet.core.FfiTrack

/** Songs whose Drop or deletion can still be undone or is on its way. */
private val AppUiState.leavingIds: Set<String>
    get() = removals.filter { it.leavesLists }.flatMapTo(mutableSetOf()) { it.ids }

/** The songs of [tracks] that may start to play. */
internal fun AppUiState.staying(tracks: List<FfiTrack>): List<FfiTrack> {
    val leaving = leavingIds
    return if (leaving.isEmpty()) tracks else tracks.filterNot { it.id in leaving }
}

/** What the screens show: no list has a leaving song. */
internal fun AppUiState.withoutLeavingSongs(): AppUiState {
    val leaving = leavingIds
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
