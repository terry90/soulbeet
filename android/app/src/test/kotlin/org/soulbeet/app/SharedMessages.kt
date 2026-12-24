package org.soulbeet.app

import org.soulbeet.core.FfiShareNotificationPayload
import org.soulbeet.core.FfiUserNotification

internal fun sharedSong(
    id: String,
    title: String,
    sender: String = "Mina",
    artist: String = "Hollow Pines",
    songs: UInt = 1u,
    isAlbum: Boolean = false,
    createdAt: String = "2026-03-05T13:30:00Z",
    unread: Boolean = true,
) = FfiUserNotification(
    id = id,
    kind = "share_received",
    title = "the server's words",
    body = "the server's words",
    sharePayload = FfiShareNotificationPayload(
        batchId = "b-$id", senderUserId = "u-$sender", senderUsername = sender, isAlbum = isAlbum, trackCount = songs,
        alreadyOwnedCount = 0u, leadTitle = if (isAlbum) "First Song" else title, leadArtist = artist,
        leadAlbum = if (isAlbum) title else "Night Garden", leadSongId = "s-$id", coverArtId = null,
    ),
    createdAt = createdAt,
    readAt = if (unread) null else createdAt,
)
