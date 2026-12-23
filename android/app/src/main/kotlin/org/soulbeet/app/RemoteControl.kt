package org.soulbeet.app

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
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

/**
 * Says whether the controlled device can be reached, with a screen and without one. When it stays away
 * [lost] ends control. Time without a connection of this phone does not count.
 */
internal class DeviceReach(private val scope: CoroutineScope, private val lost: () -> Unit) {
    private var waits: Job? = null

    @Synchronized
    fun isAway(state: FfiConnectState?, deviceId: String?): Boolean {
        val away = deviceId != null && !state.shows(deviceId)
        when {
            !away || state?.connected != true -> forget()
            waits == null -> waits = scope.launch {
                delay(DEVICE_RETURNS_WITHIN_MS)
                over()
            }
        }
        return away
    }

    @Synchronized
    fun forget() {
        waits?.cancel()
        waits = null
    }

    private fun over() {
        synchronized(this) { waits = null }
        lost()
    }
}

/**
 * Nothing can be decided about the song: the device it plays on is away, or it was dropped and that
 * device shows it until it has heard of it.
 */
internal fun AppUiState.isDecisionOff(song: DecisionSong): Boolean =
    droppedThere?.let { it in song.ids } == true ||
        removals.any { waiting -> waiting.ids.any { it in song.ids } } ||
        waitsForDeviceOf(song.ids)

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
internal fun AppUiState.waitsForDeviceOf(ids: Set<String>): Boolean {
    val shown = awayDevice?.snapshot ?: return false
    return shown.songId in ids || shown.queueSongIds.any { it in ids } || shown.queueTracks.any { it.songId in ids }
}

internal fun FfiConnectState?.shows(deviceId: String?): Boolean =
    this != null && connected && devices.any { it.deviceId == deviceId }

/** What the device last said that it plays. Null for one that has not said anything yet. */
internal fun FfiConnectState.snapshotOf(deviceId: String): FfiPlaybackSnapshot? =
    snapshots[deviceId] ?: devices.firstOrNull { it.deviceId == deviceId }?.snapshot

/** What the screen shows of the device now, for the time it cannot be reached. */
internal fun AppUiState.lastSeen(deviceId: String?): FfiConnectDevice? =
    controlledDevice?.takeIf { it.deviceId == deviceId }?.copy(snapshot = controlledSnapshot)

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
