package org.soulbeet.app.data

/** More than one listener takes out while Undo is offered. */
private const val KEPT = 20

/** The keys of what other devices took out of the queue here, see [QueueCuts]. */
internal class TakenByOthers {
    private class Taken(val songId: String, val key: String)

    private val taken = ArrayDeque<Taken>()
    private var count = 0L

    /** The key for one more copy of the song. [forget] gets the oldest key when there are too many. */
    fun add(songId: String, forget: (String) -> Unit): String {
        if (taken.size == KEPT) forget(taken.removeFirst().key)
        return "other:${count++}".also { taken.addLast(Taken(songId, it)) }
    }

    /** The keys of the last [copies] of the song, the newest first. Each is given once. */
    fun take(songId: String, copies: Int): List<String> {
        val back = taken.filter { it.songId == songId }.takeLast(copies).asReversed()
        taken.removeAll(back.toSet())
        return back.map { it.key }
    }
}
