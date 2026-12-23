package org.soulbeet.app

import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackNotice

/** An app with nothing in its player may not say so. After this time it counts as heard. */
internal const val SILENT_DEVICE_COUNTS_AFTER_MS = 10_000L

/** A device that is back loads its song before it plays it. What it starts later is new. */
internal const val PLAYS_ON_WITHIN_MS = 15_000L

/** Whom a press reaches while this phone controls another device. */
internal enum class Reach {
    DEVICE,

    /** The phone is connected, only that device is gone. */
    DEVICE_GONE,

    /** The phone itself has no connection. */
    NOBODY,
}

internal val AppUiState.reach: Reach
    get() = when {
        awayDevice == null -> Reach.DEVICE
        connectState?.connected == true -> Reach.DEVICE_GONE
        else -> Reach.NOBODY
    }

/**
 * Devices the listener has left. None of them takes this phone back by itself, also after a break,
 * until it was active and has stopped being so.
 */
internal class LeftDevices {
    private val wasActive = mutableMapOf<String, Boolean>()

    /** Leaves the controlled device and the one that is active now. Both can be gone from the list. */
    @Synchronized
    fun leave(state: FfiConnectState?, selfId: String, controlled: String?) {
        val active = state?.takeIf { it.connected }?.activeDeviceId
        listOfNotNull(controlled, active).filter { it != selfId }.forEach { wasActive.putIfAbsent(it, it == active) }
    }

    @Synchronized
    operator fun contains(deviceId: String): Boolean = deviceId in wasActive

    @Synchronized
    fun clear() = wasActive.clear()

    @Synchronized
    fun hear(state: FfiConnectState?) {
        val devices = state?.takeIf { it.connected }?.devices.orEmpty()
        val stopped = devices.filter { it.deviceId != state?.activeDeviceId && wasActive[it.deviceId] == true }
        stopped.forEach { wasActive.remove(it.deviceId) }
        wasActive.replaceAll { id, _ -> devices.any { it.deviceId == id } && id == state?.activeDeviceId }
    }
}

/**
 * Music that was brought here from a device that was away. If it comes back and still plays it, it has
 * to stop, and not this phone, as long as this phone plays that music itself. What the server says
 * about that arrives in any order.
 */
internal class TakenMusic {
    /** The server asks this phone to pause for a device that says it plays. */
    private enum class ServerPause { NOT_YET, HELD, REFUSED }

    sealed interface AfterReturn {
        data class PauseThere(val deviceId: String) : AfterReturn
        data object PauseHere : AfterReturn
    }

    private var from: String? = null
    private var songs = emptySet<String>()
    private var pause = ServerPause.NOT_YET
    private var playedHere = false

    /** Since when the device is back without playing. */
    private var silentSince: Long? = null

    @Synchronized
    fun take(deviceId: String, music: FfiPlaybackSnapshot) {
        from = deviceId
        songs = music.queueSongIds.toSet() + setOfNotNull(music.songId)
        pause = ServerPause.NOT_YET
        playedHere = false
        silentSince = null
    }

    /** Forgets the music when the listener pauses it here or controls another device. */
    @Synchronized
    fun follow(here: MediaPlaybackUiState) {
        if (here.isActive) playedHere = true
        val paused = !here.playWhenReady && !here.isPlaying
        if (here.isRemoteControlling || playedHere && paused) from = null
    }

    private fun isLate(nowMs: Long) = silentSince?.let { nowMs - it >= PLAYS_ON_WITHIN_MS } == true

    /** True for a Pause this phone must not follow, at least not before [hear]. */
    @Synchronized
    fun holdsPauseOf(deviceId: String, nowMs: Long): Boolean {
        if (from == null || deviceId != from) return false
        val late = isLate(nowMs)
        if (late || pause == ServerPause.REFUSED) from = null else pause = ServerPause.HELD
        return !late
    }

    /** The devices as the server tells them now, and the player of this phone. */
    @Synchronized
    fun hear(state: FfiConnectState, here: MediaPlaybackUiState, nowMs: Long): AfterReturn? {
        val device = from ?: return null
        if (!state.shows(device)) return null
        val there = state.snapshotOf(device) ?: return null
        val activeHere = here.isActive && !here.isRemoteControlling
        val backWithIt = if (there.isPlaying) {
            there.songId in songs
        } else {
            pause != ServerPause.REFUSED && (there.songId == null || there.songId in songs)
        }
        if (!activeHere || here.currentTrackId !in songs || !backWithIt || isLate(nowMs)) {
            from = null
            return AfterReturn.PauseHere.takeIf { pause == ServerPause.HELD && activeHere && there.isPlaying }
        }
        if (!there.isPlaying) {
            if (silentSince == null) silentSince = nowMs
            return null
        }
        silentSince = null
        when (pause) {
            ServerPause.REFUSED -> return null
            ServerPause.HELD -> from = null
            ServerPause.NOT_YET -> pause = ServerPause.REFUSED
        }
        return AfterReturn.PauseThere(device)
    }
}

/** Music is heard here, or will be in a moment. */
private val MediaPlaybackUiState.isActive: Boolean
    get() = isPlaying ||
        playWhenReady && (isBuffering || notice == PlaybackNotice.Trying || notice == PlaybackNotice.Retrying)

/**
 * What a device that is away played last, as a transfer would bring it: at the place the screen shows,
 * not at the one it would have reached since. That device may not have heard of a Drop, so the songs
 * that were dropped stay away.
 */
internal fun FfiConnectDevice.lastSeenMusic(
    positionMs: Long,
    nowMs: Long,
    wasDropped: (String) -> Boolean,
): FfiPlaybackSnapshot? =
    snapshot?.copy(
        positionMs = positionMs.coerceAtLeast(0L).toULong(),
        updatedAtMs = nowMs,
        updatedAtUnix = nowMs / 1000,
    )?.without(wasDropped)?.takeIf { it.hasTransferableContent() }

/** The next song stands there if the current one was dropped. After the last one nothing starts by itself. */
private fun FfiPlaybackSnapshot.without(wasDropped: (String) -> Boolean): FfiPlaybackSnapshot? {
    val (gone, left) = queueSongIds.indices.partition { wasDropped(queueSongIds[it]) }
    val place = queueIndex.toInt() - gone.count { it < queueIndex.toInt() }
    val tracksAt = queueTracksOffset.toInt() - queueWindowStart.toInt()
    val rest = copy(
        queueSongIds = left.map(queueSongIds::get),
        queueEndless = left.mapNotNull(queueEndless::getOrNull),
        queueIndex = place.toUInt(),
        queueTracks = queueTracks.filterNot { wasDropped(it.songId) },
        queueTracksOffset = queueTracksOffset - gone.count { it < tracksAt }.toUInt(),
    )
    val current = songId ?: queueSongIds.getOrNull(queueIndex.toInt())
    if (current == null || !wasDropped(current)) return rest
    val last = rest.queueSongIds.lastIndex
    if (last < 0) return null
    val nextId = rest.queueSongIds[minOf(place, last)]
    val next = rest.queueTracks.firstOrNull { it.songId == nextId }
    return rest.copy(
        songId = nextId,
        title = next?.title,
        artist = next?.artist,
        album = next?.album,
        coverArtId = next?.coverArtId,
        isPlaying = isPlaying && place <= last,
        positionMs = 0uL,
        durationMs = next?.durationMs ?: 0uL,
        queueIndex = minOf(place, last).toUInt(),
        isPendingDiscovery = false,
        activePlay = null,
        starred = null,
        rating = null,
    )
}
