package org.soulbeet.app

/**
 * Nothing can be decided about the song: it was dropped, and the device it plays on shows it until
 * that device has heard of it.
 */
internal fun AppUiState.isDecisionOff(song: DecisionSong): Boolean =
    droppedThere?.let { it in song.ids } == true || removals.any { waiting -> waiting.ids.any { it in song.ids } }

/** The controlled device still shows a song that is dropped for good. */
internal fun AppUiState.afterDrop(songId: String): AppUiState =
    if (songId.isNotBlank() && isRemoteControlling && controlledSnapshot?.songId == songId) copy(droppedThere = songId) else this
