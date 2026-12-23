package org.soulbeet.app

import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiPlaybackSnapshot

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
    fun leave(state: FfiConnectState?, selfId: String, controlled: String?) {
        val active = state?.takeIf { it.connected }?.activeDeviceId
        listOfNotNull(controlled, active).filter { it != selfId }.forEach { wasActive.putIfAbsent(it, it == active) }
    }

    operator fun contains(deviceId: String): Boolean = deviceId in wasActive

    fun clear() = wasActive.clear()

    fun hear(state: FfiConnectState?) {
        val devices = state?.takeIf { it.connected }?.devices.orEmpty()
        val stopped = devices.filter { it.deviceId != state?.activeDeviceId && wasActive[it.deviceId] == true }
        stopped.forEach { wasActive.remove(it.deviceId) }
        wasActive.replaceAll { id, _ -> devices.any { it.deviceId == id } && id == state?.activeDeviceId }
    }
}

/**
 * Music that was brought here from a device that was away. If it comes back and still plays it, it has
 * to stop, and not this phone. What the server says about that arrives in any order.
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

    @Synchronized
    fun take(deviceId: String, music: FfiPlaybackSnapshot) {
        from = deviceId
        songs = music.queueSongIds.toSet() + setOfNotNull(music.songId)
        pause = ServerPause.NOT_YET
    }

    /** True for a Pause this phone must not follow, at least not before [hear]. */
    @Synchronized
    fun holdsPauseOf(deviceId: String): Boolean {
        if (from == null || deviceId != from) return false
        if (pause == ServerPause.REFUSED) from = null else pause = ServerPause.HELD
        return true
    }

    /** The devices as the server tells them now, and the song of this phone. */
    @Synchronized
    fun hear(state: FfiConnectState, here: String?): AfterReturn? {
        val device = from ?: return null
        if (!state.shows(device)) return null
        val there = state.snapshotOf(device) ?: return null
        val both = there.isPlaying && there.songId in songs && here in songs
        val before = pause
        if (both && before == ServerPause.NOT_YET) pause = ServerPause.REFUSED
        if (!both || before == ServerPause.HELD) from = null
        return when {
            both && before != ServerPause.REFUSED -> AfterReturn.PauseThere(device)
            !both && before == ServerPause.HELD -> AfterReturn.PauseHere
            else -> null
        }
    }
}

/**
 * What a device that is away played last, as a transfer would bring it: at the place the screen shows,
 * not at the one it would have reached since.
 */
internal fun FfiConnectDevice.lastSeenMusic(positionMs: Long, nowMs: Long): FfiPlaybackSnapshot? =
    snapshot?.takeIf { it.hasTransferableContent() }?.copy(
        positionMs = positionMs.coerceAtLeast(0L).toULong(),
        updatedAtMs = nowMs,
        updatedAtUnix = nowMs / 1000,
    )
