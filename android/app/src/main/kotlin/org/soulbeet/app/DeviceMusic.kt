package org.soulbeet.app

import org.soulbeet.core.FfiPlaybackSnapshot

/** Notices music that somebody starts on the device under control itself, as the other clients do. */
internal class DeviceMusic {
    private var lastDevice: String? = null
    private var last: FfiPlaybackSnapshot? = null
    private var answerDueMs = 0L

    /** The listener chose something from here. The next change the device reports is its answer. */
    fun chosenFromHere(nowMs: Long) {
        answerDueMs = nowMs + 15_000L
    }

    /** Takes a report and says whether somebody else chose what the device plays now. */
    fun report(deviceId: String, now: FfiPlaybackSnapshot?, nowMs: Long): Boolean {
        val isSame = deviceId == lastDevice
        val before = last
        lastDevice = deviceId
        last = now
        if (!isSame || now == null) return false
        val chosen = if (before == null) now.songId != null else now.chosenSince(before)
        val answers = nowMs < answerDueMs
        if (answers && (chosen || now.songId != before?.songId || now.isPlaying != before?.isPlaying)) {
            // The song and the queue may come in two reports.
            answerDueMs = minOf(answerDueMs, nowMs + 1_000L)
        }
        return chosen && !answers
    }
}

/**
 * Whether somebody chose other music or other songs on this device since [before]. A song that was
 * over and the songs of Endless change the report as well, but nobody chose them.
 */
internal fun FfiPlaybackSnapshot.chosenSince(before: FfiPlaybackSnapshot): Boolean =
    queueChangedSince(before) || (songId != before.songId && !songWasOver(before))

private fun FfiPlaybackSnapshot.songWasOver(before: FfiPlaybackSnapshot): Boolean {
    if (before.songId == null) return false
    val length = before.durationMs.toLong()
    val heard = before.positionMs.toLong() + (reportedAtMs() - before.reportedAtMs()).coerceAtLeast(0L)
    // Lengths are rounded, and a report takes its time.
    return length == 0L || (before.isPlaying && heard + 5_000L >= length)
}

private fun FfiPlaybackSnapshot.queueChangedSince(before: FfiPlaybackSnapshot): Boolean {
    if (shuffle || before.shuffle) {
        // Shuffle may order the songs anew, so only the songs themselves are compared.
        return hasWholeQueue() && before.hasWholeQueue() && chosenSongs() != before.chosenSongs()
    }
    val first = maxOf(queueWindowStart, before.queueWindowStart).toInt()
    val end = maxOf(queueWindowStart.toInt() + queueSongIds.size, before.queueWindowStart.toInt() + before.queueSongIds.size)
    return (first until end).any { place ->
        val now = queuePlace(place)
        val then = before.queuePlace(place)
        when {
            now != null && then != null -> now.first != then.first && !(now.second && then.second)
            now != null -> !now.second && before.hasWholeQueue()
            then != null -> !then.second && hasWholeQueue()
            else -> false
        }
    }
}

private fun FfiPlaybackSnapshot.chosenSongs(): List<String> =
    queueSongIds.filterIndexed { row, _ -> !isEndless(row) }.sorted()

/** The song at a place of the full queue, and whether Endless put it there. */
private fun FfiPlaybackSnapshot.queuePlace(place: Int): Pair<String, Boolean>? {
    val row = place - queueWindowStart.toInt()
    return queueSongIds.getOrNull(row)?.let { it to isEndless(row) }
}

/** An older app does not tell which songs are from Endless, so with Endless on any may be. */
private fun FfiPlaybackSnapshot.isEndless(row: Int): Boolean = queueEndless.getOrElse(row) { endless }

/** A report holds no more than 500 songs around the current one. */
private fun FfiPlaybackSnapshot.hasWholeQueue(): Boolean = queueSongIds.size < SoulbeetConnectController.MAX_QUEUE_SONG_IDS

private fun FfiPlaybackSnapshot.reportedAtMs(): Long =
    if (updatedAtMs > 0L) updatedAtMs else updatedAtUnix * 1_000L
