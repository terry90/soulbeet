package org.soulbeet.app

import kotlinx.coroutines.Deferred
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaRepository

/** How long a controlled device may be gone while this phone is connected. */
internal const val DEVICE_RETURNS_WITHIN_MS = 60_000L

/** The songs nothing can be decided about now. */
internal val AppUiState.decisionsOff: DecisionsOff
    get() = DecisionsOff(
        leaving = removals.flatMapTo(HashSet()) { it.ids } + setOfNotNull(droppedThere),
        away = awayDevice?.snapshot?.songIds.orEmpty(),
    )

internal fun AppUiState.isDecisionOff(song: DecisionSong): Boolean = decisionsOff.of(song) != null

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

/** The library here does not know every song that another device plays. What was pressed for such a song stays. */
internal fun AppUiState.withLibraryAnswer(
    details: FfiTrack?,
    discovery: FfiDiscoveryTrack?,
    queue: List<FfiTrack>,
): AppUiState = copy(
    remoteTrackDetails = details ?: remoteTrackDetails?.takeIf { it.id == controlledSnapshot?.songId },
    remoteDiscoveryInfo = discovery,
    remoteQueueTracks = queue.withKept(keptSongs),
)

/**
 * Takes every copy of the songs out of the queue of the controlled device, the last row first. Each
 * command names its song, so that a queue that moved meanwhile loses no other one.
 */
internal fun AppUiState.removalsThere(songIds: List<String>): List<FfiConnectCommand> {
    val shown = controlledSnapshot?.takeIf { awayDevice == null } ?: return emptyList()
    return shown.removalsOf(*songIds.toTypedArray())
}

internal fun FfiPlaybackSnapshot.removalsOf(vararg songIds: String): List<FfiConnectCommand> =
    songIds.distinct()
        .flatMap { id -> findAllRemoteQueueIndicesForTrackId(this, id).map { it to id } }
        .sortedByDescending { (index, _) -> index }
        .map { (index, id) -> FfiConnectCommand.RemoveFromQueue(index, id) }

/**
 * So many [copies] of a song were taken out of the queue of another device. [sent] says whether the
 * commands left this phone.
 */
internal class TakenThere(val device: FfiConnectDevice, val copies: Int, val sent: Deferred<Boolean>)

/** The song stands in the queue of a device that cannot be reached. */
internal fun AppUiState.waitsForDeviceOf(ids: Set<String>): Boolean = ids.any { it in decisionsOff.away }

private val FfiPlaybackSnapshot.songIds: Set<String>
    get() = setOfNotNull(songId) + queueSongIds + queueTracks.map { it.songId }

internal fun FfiConnectState?.shows(deviceId: String?): Boolean =
    this != null && connected && devices.any { it.deviceId == deviceId }

/** What the device last said that it plays. Null for one that has not said anything yet. */
internal fun FfiConnectState.snapshotOf(deviceId: String): FfiPlaybackSnapshot? =
    snapshots[deviceId] ?: devices.firstOrNull { it.deviceId == deviceId }?.snapshot

/** The device in the list, with what it last said that it plays. */
internal fun FfiConnectState.deviceNow(deviceId: String): FfiConnectDevice? =
    devices.takeIf { connected }?.firstOrNull { it.deviceId == deviceId }?.copy(snapshot = snapshotOf(deviceId))

/** The song that is loaded here was decided about on another device. */
internal fun SoulbeetMediaRepository.applyCuration(patch: FfiCurationPatch) {
    val shown = playbackState.value.takeIf { it.currentTrackId == patch.songId.trim() }?.toTrackActionContext() ?: return
    updateTrackContext(
        shown.copy(
            isStarred = patch.starred ?: shown.isStarred,
            userRating = patch.rating?.toInt()?.coerceIn(0, 5) ?: shown.userRating,
            isPendingDiscovery = shown.isPendingDiscovery && patch.kept != true && patch.dropped != true,
        ),
    )
}
