package org.soulbeet.app

import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDeviceMove
import org.soulbeet.core.FfiMoveAnswer
import org.soulbeet.core.FfiMoveEnd
import org.soulbeet.core.FfiMoveNews
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.isMovedAway
import org.soulbeet.core.moveAnswerDueIn
import org.soulbeet.core.moveHeard
import org.soulbeet.core.moveListed
import org.soulbeet.core.moveShownFor
import org.soulbeet.core.songThere

/** A move of the music. Its rules are the ones of the website, in `lib/shared/src/device_move.rs`. */
typealias DeviceMove = FfiDeviceMove
typealias MoveEnd = FfiMoveEnd

/** The song that gives way when the listener agrees to a move. Empty for a queue without one. */
internal fun FfiPlaybackSnapshot.givesWay(): String = songThere(this).orEmpty()

/** [this] is what the phone [here] holds itself. The server knows whether that was moved away. */
internal fun FfiPlaybackSnapshot.asListed(here: String, state: FfiConnectState?): FfiPlaybackSnapshot =
    copy(movedAway = isMovedAway(this, state?.takeIf { it.connected }?.snapshotOf(here)))

/** The devices with everything that is known about their music. */
internal fun FfiConnectState.devicesWithMusic() = devices.map { it.copy(snapshot = snapshotOf(it.deviceId)) }

/**
 * A device that was tapped and has music of its own. Nothing moves before the listener says which
 * music should play there.
 */
data class MoveQuestion(val device: MoveEnd, val held: FfiPlaybackSnapshot)

/** At most one move is open. The listener decides about it, never a timer. */
class DeviceMoves(
    private val scope: CoroutineScope,
    internal val clock: () -> Long = SystemClock::elapsedRealtime,
) {
    private val _open = MutableStateFlow<DeviceMove?>(null)
    val open: StateFlow<DeviceMove?> = _open.asStateFlow()

    private val _question = MutableStateFlow<MoveQuestion?>(null)
    val question: StateFlow<MoveQuestion?> = _question.asStateFlow()

    /** Null closes it without an answer. */
    fun askWhich(question: MoveQuestion?) {
        _question.value = question
    }

    private val _arrived = MutableStateFlow<DeviceMove?>(null)

    /** The other device has the music. Whoever takes the controls there calls [forget]. */
    val arrived: StateFlow<DeviceMove?> = _arrived.asStateFlow()

    private fun now() = clock().toULong()

    /** Asked after the music has paused here. */
    fun ask(move: DeviceMove) {
        forget()
        _open.value = move
        scope.launch {
            delay(moveAnswerDueIn(move, now()).toLong())
            unanswered(move.id)
        }
    }

    /** Android has ended the app while this one was open. */
    internal fun goOn(move: DeviceMove) =
        if (move.isMoving && move.askedAtMs <= now()) ask(move) else _open.value = move.copy(isMoving = false)

    /** The message did not leave, the other device is gone or its time is over. */
    fun unanswered(id: String) = _open.update { if (it?.id == id) it.copy(isMoving = false) else it }

    /** A delay stands still while the phone sleeps. */
    fun looksAtTheClock() {
        val open = _open.value?.takeIf { it.isMoving } ?: return
        if (moveAnswerDueIn(open, now()) == 0uL) unanswered(open.id)
    }

    /** The listener chose something else. No answer counts any more. */
    fun forget() {
        askWhich(null)
        forgetMove()
    }

    /** The music changed without the listener, who can still answer the question. */
    fun forgetMove() {
        _open.value = null
        _arrived.value = null
    }

    /** A device tells what it plays. */
    fun heard(deviceId: String, said: FfiPlaybackSnapshot) = learns { moveHeard(it, deviceId, said) }

    /** The server tells who is there. An empty list only means that the connection is new. */
    fun listed(state: FfiConnectState) {
        if (!state.connected || state.devices.isEmpty() || _open.value == null) return
        val devices = state.devicesWithMusic()
        learns { moveListed(it, devices) }
        looksAtTheClock()
    }

    private fun learns(hears: (DeviceMove) -> FfiMoveNews) {
        while (true) {
            val open = _open.value ?: return
            val news = hears(open)
            if (!_open.compareAndSet(open, news.music)) continue
            return when (news.answer) {
                FfiMoveAnswer.CONFIRMED -> confirm(news.music)
                FfiMoveAnswer.GONE -> unanswered(news.music.id)
                FfiMoveAnswer.OVERTAKEN -> forget()
                FfiMoveAnswer.OPEN -> Unit
            }
        }
    }

    private fun confirm(move: DeviceMove) {
        scope.launch {
            delay(moveShownFor(move, now()).toLong())
            _arrived.value = _open.value?.takeIf { it.id == move.id } ?: return@launch
        }
    }
}
