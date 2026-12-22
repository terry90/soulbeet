package org.soulbeet.app.ui.screens

import org.soulbeet.app.QueueTrack

/** A song of the queue with a name that stays the same when it moves. */
internal data class QueueRow(val key: String, val entry: QueueTrack) {
    val at: Int get() = entry.displayIndex
}

internal data class QueueSections(
    val playing: QueueRow?,
    val upNext: List<QueueRow>,
    val endless: List<QueueRow>,
    val earlier: List<QueueRow>,
) {
    val movable: List<QueueRow> = upNext + endless + earlier

    /** Every song, in the order they play. */
    val order: List<String> = (movable + listOfNotNull(playing)).sortedBy { it.at }.map { it.key }

    /**
     * The places a song can take. Songs stay on their side of the playing one, and queued songs stay
     * ahead of what Endless added. An Endless song that goes up among them becomes a queued one.
     */
    fun moveRange(row: QueueRow): IntRange? {
        val upcoming = upNext.firstOrNull() ?: endless.firstOrNull()
        val range = when (row) {
            in upNext -> upNext.first().at..upNext.last().at
            in endless -> (upcoming ?: return null).at..endless.last().at
            in earlier -> earlier.first().at..earlier.last().at
            else -> return null
        }
        return range.takeIf { it.first < it.last }
    }
}

/** Copies of one song are told apart by counting them. */
internal fun queueSections(entries: List<QueueTrack>, playingAt: Int): QueueSections {
    val copies = HashMap<String, Int>()
    val rows = entries.map { entry ->
        val copy = copies.merge(entry.track.id, 1, Int::plus)
        QueueRow("${entry.track.id}#$copy", entry)
    }
    val (endless, upNext) = rows.filter { it.at > playingAt }.partition { it.entry.isEndless }
    return QueueSections(
        playing = rows.firstOrNull { it.at == playingAt },
        upNext = upNext,
        endless = endless,
        earlier = rows.filter { it.at < playingAt },
    )
}

/** Where a row is drawn while nothing moves. */
internal data class RowBounds(val at: Int, val top: Int, val height: Int) {
    val middle: Float get() = top + height / 2f
}

/**
 * The place a dragged song would take. [visible] are the rows on screen, by place: the row it comes
 * from may have scrolled away, and then the ones before or after count as passed.
 */
internal fun dropPlace(from: Int, range: IntRange, middle: Float, visible: List<RowBounds>): Int {
    val rows = visible.filter { it.at in range }.sortedBy { it.at }
    val after = rows.filter { it.at > from }
    val before = rows.filter { it.at < from }
    after.lastOrNull { middle > it.middle }?.let { return it.at }
    before.firstOrNull { middle < it.middle }?.let { return it.at }
    if (rows.any { it.at == from }) return from
    return when {
        after.isNotEmpty() -> after.first().at - 1
        before.isNotEmpty() -> before.last().at + 1
        else -> from
    }
}
