package org.soulbeet.app.data

import android.os.SystemClock
import androidx.annotation.PluralsRes
import androidx.annotation.StringRes
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** What a notice says, as resources, so that it follows a change of language. */
sealed interface UndoMessage {
    data class Text(@StringRes val id: Int, val title: String) : UndoMessage

    data class Count(@PluralsRes val id: Int, val count: Int) : UndoMessage
}

/** An action that can still be taken back. The deadline is in [SystemClock.elapsedRealtime]. */
data class UndoNotice(
    val key: String,
    val message: UndoMessage,
    val deadlineMs: Long,
)

/**
 * One action and what happens to it: [onUndo], [onUndoneElsewhere] or [onCommit] runs, once, or
 * none of them when it is withdrawn.
 */
class UndoOffer(
    val key: String,
    val message: UndoMessage,
    /** Actions that lose their meaning together, see [UndoHost.withdrawGroup]. */
    val group: String? = null,
    /** Commits the others of its group at once. */
    val alone: Boolean = false,
    val onUndoneElsewhere: () -> Unit = {},
    val onUndo: () -> Unit,
    val onCommit: suspend () -> Unit,
)

/**
 * Gives actions five seconds to be taken back. Each one has a deadline of its own that no screen
 * can extend. Several can be open at once: the newest is shown, the others run on behind it.
 *
 * Call it from the main thread. Commits run on [commitScope], which outlives the screen.
 */
class UndoHost(
    private val timerScope: CoroutineScope,
    private val commitScope: CoroutineScope,
    private val clockMs: () -> Long = SystemClock::elapsedRealtime,
) {
    private class Open(val offer: UndoOffer, val notice: UndoNotice, var timer: Job? = null)

    /** Oldest first. */
    private val open = mutableListOf<Open>()
    private val _notice = MutableStateFlow<UndoNotice?>(null)

    /** The newest action that can be taken back. */
    val notice: StateFlow<UndoNotice?> = _notice.asStateFlow()

    /** The same action again, or one that stands alone in its group, commits what was open. */
    fun offer(offer: UndoOffer) {
        val displaced = take { it.key == offer.key || (offer.alone && it.group != null && it.group == offer.group) }
        val entry = Open(offer, UndoNotice(offer.key, offer.message, clockMs() + UNDO_WINDOW_MS))
        open += entry
        publish()
        commit(displaced)
        entry.timer = timerScope.launch {
            // A timer may end a little early against the clock.
            repeat(3) {
                delay((entry.notice.deadlineMs - clockMs()).coerceIn(0, UNDO_WINDOW_MS))
            }
            commit(take { it === offer })
        }
    }

    /** False when it is too late or the action is gone. Nothing happens then. */
    fun undo(key: String): Boolean {
        val entry = open.lastOrNull { it.offer.key == key } ?: return false
        if (clockMs() >= entry.notice.deadlineMs) return false
        take { it === entry.offer }
        entry.offer.onUndo()
        return true
    }

    /** The listener took it back in another place, such as the notification. */
    fun undoneElsewhere(key: String) = take { it.key == key }.forEach { it.onUndoneElsewhere() }

    /** Forgets an action without undoing or committing it. */
    fun withdraw(key: String) {
        take { it.key == key }
    }

    fun withdrawGroup(group: String) {
        take { it.group == group }
    }

    fun withdrawAll() {
        take { true }
    }

    /** Commits what is open in a group before the caller goes on. */
    suspend fun finish(group: String) = take { it.group == group }.forEach { it.onCommit() }

    /** Commits everything now, before the screen goes. */
    fun flush() = commit(take { true })

    private fun take(matches: (UndoOffer) -> Boolean): List<UndoOffer> {
        val taken = open.filter { matches(it.offer) }
        if (taken.isEmpty()) return emptyList()
        open.removeAll(taken)
        publish()
        taken.forEach { it.timer?.cancel() }
        return taken.map { it.offer }
    }

    private fun commit(offers: List<UndoOffer>) {
        for (offer in offers) commitScope.launch { offer.onCommit() }
    }

    private fun publish() {
        _notice.value = open.lastOrNull()?.notice
    }

    companion object {
        const val UNDO_WINDOW_MS: Long = 5_000L
    }
}
