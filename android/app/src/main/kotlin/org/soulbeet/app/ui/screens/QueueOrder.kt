package org.soulbeet.app.ui.screens

import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.listSaver
import org.soulbeet.app.QueueTrack
import org.soulbeet.app.data.UndoHost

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
    /** The parts a song can be moved in and removed from, below the playing one. */
    val parts: List<List<QueueRow>> = listOf(upNext, endless, earlier)

    val movable: List<QueueRow> = parts.flatten()

    /** Which songs stand in which part. A song that leaves Endless may keep its place in the order. */
    val places: List<List<String>> = (parts + listOf(listOfNotNull(playing))).map { part -> part.map { it.key } }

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

/**
 * The song a dialog moves. The same song can stand in the queue twice, so it is followed by its
 * place. After a move that is [goesTo], as soon as the queue has it there.
 */
internal data class AskedSong(
    val id: String,
    val at: Int,
    val goesTo: Int = at,
    /** Whether the dialog has room for "Add to up next". It keeps it, so that no button moves. */
    val fromEndless: Boolean,
) {
    fun rowIn(sections: QueueSections): QueueRow? {
        fun songAt(place: Int) = sections.movable.firstOrNull { it.at == place && it.entry.track.id == id }
        return songAt(goesTo) ?: songAt(at)
    }

    fun movedTo(from: Int, to: Int) = copy(at = from, goesTo = to)

    companion object {
        val Saver: Saver<AskedSong?, Any> = listSaver(
            save = { asked -> asked?.run { listOf(id, at, goesTo, fromEndless) }.orEmpty() },
            restore = { (id, at, goesTo, fromEndless) ->
                AskedSong(id as String, at as Int, goesTo as Int, fromEndless as Boolean)
            },
        )
    }
}

/** Keeps presses from what has just moved under the finger. */
internal class QueueRests(private val clockMs: () -> Long) {
    private var playingAt = 0
    private var count = 0
    private var minusRestsUntilMs = 0L
    private var switchRestsUntilMs = 0L
    private var listRestsUntilMs = 0L

    /** Whether a press on a minus counts. After it Up next is shorter, and the switch of Endless comes under the finger. */
    fun takesMinus(): Boolean {
        switchRestsUntilMs = clockMs() + UndoHost.PLACE_REST_MS
        return clockMs() >= minusRestsUntilMs
    }

    fun takesSwitch(): Boolean = clockMs() >= switchRestsUntilMs

    /** A dialog has closed under the finger, and the list it lay over would get the second press. */
    fun afterDialog() {
        listRestsUntilMs = clockMs() + UndoHost.PLACE_REST_MS
    }

    fun takesPress(): Boolean = clockMs() >= listRestsUntilMs

    /** Another song plays although none has left the queue: every minus now stands where another one was. */
    fun follow(playingAt: Int, count: Int) {
        if (this.count in 1..count && playingAt != this.playingAt) minusRestsUntilMs = clockMs() + UndoHost.PLACE_REST_MS
        this.playingAt = playingAt
        this.count = count
    }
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
