package org.soulbeet.media

import java.util.Locale
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiTrack

/** Whether the listener is asked to keep or drop it. A song of a seasonal mix leaves with its season. */
val FfiTrack.waitsForDecision: Boolean get() = isDiscovery && !isSeasonal

/** It is not in the library and leaves with its season. */
val FfiTrack.leavesWithSeason: Boolean get() = isDiscovery && isSeasonal

val FfiDiscoveryTrack.isSeasonal: Boolean
    get() = !mixSlug.isNullOrBlank() || profileSlug?.startsWith("Seasonal:", ignoreCase = true) == true

/**
 * Whether a song that its mix called staged still is, when the library here does not say so. Without a
 * row in [rows] it is not synced yet. A row that was only added or removed says that it was decided about.
 */
fun isStillStaged(track: FfiTrack, rows: List<FfiDiscoveryTrack>): Boolean {
    if (track.starred) return false
    val statuses = rows.filter { it.songId == track.id }.map { it.status.trim().lowercase(Locale.US) }
    return "pending" in statuses || statuses.none { it == "promoted" || it == "removed" }
}
