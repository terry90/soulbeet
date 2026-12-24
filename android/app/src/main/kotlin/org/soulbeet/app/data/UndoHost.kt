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
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull

/** What a notice says, as resources, so that it follows a change of language. */
sealed interface UndoMessage {
    data class Text(@StringRes val id: Int, val title: String) : UndoMessage

    data class Count(@PluralsRes val id: Int, val count: Int) : UndoMessage

    /** One star, for which the file may be deleted. [certain] when the setting is known to be on. */
    data class OneStar(val title: String, val certain: Boolean) : UndoMessage
}

/** An action that can still be taken back. The deadline is in [SystemClock.elapsedRealtime]. */
data class UndoNotice(
    val key: String,
    val message: UndoMessage,
    val deadlineMs: Long,
    /** Set while the notice before it has only just gone, see [UndoHost.PLACE_REST_MS]. */
    val placeRestsUntilMs: Long = 0L,
)

/**
 * One action and what happens to it: one of [onUndo], [onUndoneElsewhere], [onCommit] and [onLeave]
 * runs, once, or none when it is withdrawn.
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
    /** Replaces [onCommit] when the app closes or the session ends. */
    val onLeave: suspend () -> Unit = {},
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

    /** Commits that are on their way, and some that are done. */
    private val commits = mutableListOf<Job>()
    private val _notice = MutableStateFlow<UndoNotice?>(null)
    private var placeRestsUntilMs = 0L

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

    /**
     * False when it is too late or the action is gone. Timers stand still while the device sleeps,
     * so a late press commits what its timer still holds.
     */
    fun undo(key: String): Boolean {
        val entry = open.lastOrNull { it.offer.key == key } ?: return false
        val taken = take { it === entry.offer }
        if (clockMs() >= entry.notice.deadlineMs) {
            commit(taken)
            return false
        }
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

    fun isOpen(key: String): Boolean = open.any { it.offer.key == key }

    /**
     * Hands over what is still open. The job also waits for commits that are on their way, and ends
     * after [LEAVE_LIMIT_MS] at the latest.
     */
    fun leave(): Job {
        val leaving = take { true }
        val running = commits.toList()
        return commitScope.launch {
            withTimeoutOrNull(LEAVE_LIMIT_MS) {
                for (offer in leaving) launch { offer.onLeave() }
                running.joinAll()
            }
        }
    }

    private fun take(matches: (UndoOffer) -> Boolean): List<UndoOffer> {
        val taken = open.filter { matches(it.offer) }
        if (taken.isEmpty()) return emptyList()
        open.removeAll(taken)
        publish()
        taken.forEach { it.timer?.cancel() }
        return taken.map { it.offer }
    }

    private fun commit(offers: List<UndoOffer>) {
        commits.removeAll { it.isCompleted }
        offers.mapTo(commits) { offer -> commitScope.launch { offer.onCommit() } }
    }

    private fun publish() {
        val shown = _notice.value
        if (shown != null && open.none { it.offer.key == shown.key && it.notice.deadlineMs == shown.deadlineMs }) {
            placeRestsUntilMs = clockMs() + PLACE_REST_MS
        }
        _notice.value = open.lastOrNull()?.notice?.copy(placeRestsUntilMs = placeRestsUntilMs)
    }

    companion object {
        const val UNDO_WINDOW_MS: Long = 5_000L

        /** A press meant for a notice that has just gone must not reach what lies under it. */
        const val PLACE_REST_MS: Long = 500L

        /** How long closing the app or signing out waits for what is still open. */
        const val LEAVE_LIMIT_MS: Long = 2_000L
    }
}
