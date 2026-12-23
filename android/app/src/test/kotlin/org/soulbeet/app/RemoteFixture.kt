package org.soulbeet.app

import org.soulbeet.core.FfiConnectQueueItem
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiPlaybackSnapshot

/** What another device says that it plays. */
internal fun remoteSnapshot(
    queue: List<String>,
    at: Int = 0,
    pending: Boolean = true,
    playing: Boolean = true,
) = FfiPlaybackSnapshot(
    songId = queue.getOrNull(at),
    title = queue.getOrNull(at),
    artist = "Artist",
    album = "Album",
    coverArtId = null,
    isPlaying = playing,
    positionMs = 10_000uL,
    durationMs = 180_000uL,
    queueSongIds = queue,
    queueEndless = emptyList(),
    queueIndex = at.toUInt(),
    queueWindowStart = 0u,
    volume = 0.8f,
    isPendingDiscovery = pending,
    updatedAtUnix = 1_000L,
    updatedAtMs = 1_000_000L,
    shuffle = false,
    repeatMode = FfiConnectRepeatMode.OFF,
    muted = false,
    queueTracks = queue.map { FfiConnectQueueItem(it, it, "Artist", "Album", null, 180_000uL) },
    queueTracksOffset = 0u,
    endless = false,
)
