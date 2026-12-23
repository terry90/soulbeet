package org.soulbeet.app

import kotlinx.coroutines.Deferred
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.MediaPlaybackUiState

/**
 * Nothing can be decided about the song: it was dropped, and the device it plays on shows it until
 * that device has heard of it.
 */
internal fun AppUiState.isDecisionOff(song: DecisionSong): Boolean =
    droppedThere?.let { it in song.ids } == true || removals.any { waiting -> waiting.ids.any { it in song.ids } }

/** The controlled device still shows a song that is dropped for good. */
internal fun AppUiState.afterDrop(songId: String): AppUiState =
    if (songId.isNotBlank() && isRemoteControlling && controlledSnapshot?.songId == songId) copy(droppedThere = songId) else this

/** A decision made on another device. The device that plays the song may repeat its old state for a while. */
internal fun AppUiState.afterDecisionElsewhere(patch: FfiCurationPatch, songId: String): AppUiState = when {
    patch.dropped == true -> afterDrop(songId)
    patch.kept == true || patch.starred == true -> copy(keptSongs = keptSongs + songId)
    else -> this
}

/** A kept song never waits for a decision again. */
internal fun MediaPlaybackUiState.withKept(kept: Set<String>): MediaPlaybackUiState =
    if (isPendingDiscovery && currentTrackId in kept) copy(isPendingDiscovery = false) else this

internal fun List<FfiTrack>.withKept(kept: Set<String>): List<FfiTrack> =
    if (kept.isEmpty()) this else map { if (it.isDiscovery && it.id in kept) it.copy(isDiscovery = false) else it }

/**
 * Takes every copy of the songs out of the queue of the controlled device, the last row first. Each
 * command names its song, so that a queue that moved meanwhile loses no other one.
 */
internal fun AppUiState.removalsThere(songIds: List<String>): List<FfiConnectCommand> {
    val shown = controlledSnapshot ?: return emptyList()
    return songIds.distinct()
        .flatMap { id -> findAllRemoteQueueIndicesForTrackId(shown, id).map { it to id } }
        .sortedByDescending { (index, _) -> index }
        .map { (index, id) -> FfiConnectCommand.RemoveFromQueue(index, id) }
}

/** A song was taken out of the queue of another device. [sent] says whether the commands left this phone. */
internal class TakenThere(val device: FfiConnectDevice, val sent: Deferred<Boolean>)

internal fun AppUiState.isOnline(device: FfiConnectDevice): Boolean =
    connectState?.connected == true && connectState.devices.any { it.deviceId == device.deviceId }
