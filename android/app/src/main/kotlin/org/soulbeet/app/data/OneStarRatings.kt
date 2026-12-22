package org.soulbeet.app.data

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
internal class OneStarRatings(private val undoHost: UndoHost) {
    private val newest = ConcurrentHashMap<String, Long>()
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

    fun hold(songId: String, title: String, certain: Boolean, press: Long, onCommit: suspend () -> Unit) {
        _waiting.update { it + songId }
        undoHost.offer(
            UndoOffer(
                key = KEY + songId,
                message = UndoMessage.OneStar(title, certain),
                onUndo = { settled(songId) },
                onCommit = {
                    onCommit()
                    if (newest[songId] == press) settled(songId)
                },
            ),
        )
    }

    /** One after the other, so that an older rating of a song never lands on a newer one. */
    suspend fun <T> send(songId: String, press: Long, store: suspend () -> T): T? = sends.withLock {
        if (newest[songId] == press) store() else null
    }

    private fun settled(songId: String) = _waiting.update { it - songId }

    /** The song is gone. */
    fun forget(songId: String) {
        undoHost.withdraw(KEY + songId)
        newest.remove(songId)
        settled(songId)
    }

    /** For the next account. Withdraw the offers of the [undoHost] too. */
    fun forgetAll() {
        newest.clear()
        _waiting.value = emptySet()
    }

    private companion object {
        const val KEY = "rate:"
    }
}
