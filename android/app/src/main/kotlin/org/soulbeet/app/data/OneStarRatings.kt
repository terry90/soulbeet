package org.soulbeet.app.data

import android.os.SystemClock
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import java.util.concurrent.ConcurrentHashMap

/**
 * Holds one star back for five seconds while the song may be deleted for it. Until then nothing is
 * stored or sent. Call everything but [send] from the main thread.
 */
internal class OneStarRatings(
    private val undoHost: UndoHost,
    private val clockMs: () -> Long = SystemClock::elapsedRealtime,
) {
    private class Sent(val rating: Int, val atMs: Long)

    private class Held(var before: Int?, var pressedMs: Long)

    private val newest = ConcurrentHashMap<String, Long>()
    private val held = ConcurrentHashMap<String, Held>()

    /** Stored here and not reported back by the server yet, oldest first. */
    private val sent = ConcurrentHashMap<String, List<Sent>>()
    private val sends = Mutex()
    private var presses = 0L
    private val _waiting = MutableStateFlow<Set<String>>(emptySet())

    /** Songs shown with one star that the app does not have stored yet. */
    val waiting: StateFlow<Set<String>> = _waiting.asStateFlow()

    /** A new rating of a song. It replaces the one that waits, and goes before one on its way. */
    fun press(songId: String): Long {
        undoHost.withdraw(KEY + songId)
        settled(songId)
        presses += 1
        newest[songId] = presses
        return presses
    }

    /**
     * True when [rating] only presses the star again that waits. Right after the first press that
     * is nothing, later it is Undo. A star that is shown clears the rating, so 0 counts too.
     */
    fun pressedAgain(songId: String, rating: Int): Boolean {
        val star = held[songId].takeIf { rating <= 1 && undoHost.isOpen(KEY + songId) } ?: return false
        val now = clockMs()
        val quick = now - star.pressedMs < SAME_PRESS_MS
        star.pressedMs = now
        if (!quick) undoHost.undo(KEY + songId)
        return true
    }

    /** [before] is the rating the song has until then. */
    fun hold(
        songId: String,
        title: String,
        before: Int?,
        certain: Boolean,
        press: Long,
        onCommit: suspend () -> Unit,
    ) {
        held[songId] = Held(before, clockMs())
        val give: suspend () -> Unit = {
            onCommit()
            if (newest[songId] == press) settled(songId)
        }
        _waiting.update { it + songId }
        undoHost.offer(
            UndoOffer(
                key = KEY + songId,
                message = UndoMessage.OneStar(title, certain),
                onUndo = { settled(songId) },
                onCommit = give,
                // Closed before the five seconds are over, the app still stores it.
                onLeave = give,
            ),
        )
    }

    /** One after the other, so that an older rating of a song never lands on a newer one. */
    suspend fun <T> send(songId: String, rating: Int, press: Long, store: suspend () -> T): T? = sends.withLock {
        if (newest[songId] != press) return@withLock null
        sent[songId] = sentLately(songId) + Sent(rating, clockMs())
        store()
    }

    /**
     * The server says what a song has. False when what is shown here is newer. A rating given
     * somewhere else ends the star that waits.
     */
    fun reported(songId: String, rating: Int): Boolean {
        val own = sentLately(songId)
        val at = own.indexOfFirst { it.rating == rating }
        if (at >= 0) sent[songId] = own.drop(at + 1)
        val star = held[songId]
        if (star != null) {
            // What was sent from here is what the song has under the star, however often it is told.
            if (at >= 0) star.before = rating
            if (rating == star.before) return false
            forget(songId)
            return true
        }
        return own.size == at + 1
    }

    private fun sentLately(songId: String) =
        sent[songId].orEmpty().filter { clockMs() - it.atMs < ECHO_MS }

    private fun settled(songId: String) {
        held.remove(songId)
        _waiting.update { it - songId }
    }

    /** The song is gone. */
    fun forget(songId: String) {
        undoHost.withdraw(KEY + songId)
        newest.remove(songId)
        settled(songId)
    }

    /** For the next account. No star that waits is sent. */
    fun forgetAll() {
        held.keys.forEach { undoHost.withdraw(KEY + it) }
        newest.clear()
        held.clear()
        sent.clear()
        _waiting.value = emptySet()
    }

    private companion object {
        const val KEY = "rate:"

        /** A press on the same star within this time belongs to the one before. */
        const val SAME_PRESS_MS = 500L

        /** How long the server may take to report a rating back that was stored here. */
        const val ECHO_MS = 30_000L
    }
}
