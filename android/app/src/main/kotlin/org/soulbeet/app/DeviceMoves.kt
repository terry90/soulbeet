package org.soulbeet.app

import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiMoveReceipt
import org.soulbeet.core.FfiPlaybackSnapshot

/** How long the other device has before the listener is told that it did not answer. */
internal const val MOVE_ANSWER_MS = 10_000L

/** A move is shown at least this long, a flash cannot be read. */
internal const val MOVE_SHOWN_MS = 500L

/** The song a device plays or holds. */
internal fun FfiPlaybackSnapshot.songThere(): String? =
    (songId ?: queueSongIds.getOrNull(queueIndex.toInt()))?.takeIf { it.isNotBlank() }

/** What a device has of its own. */
sealed interface MusicThere {
    data object Nothing : MusicThere

    /** The song that would move is there already. */
    data class Same(val playing: Boolean) : MusicThere
    data class Own(val title: String?, val playing: Boolean) : MusicThere
}

internal fun FfiPlaybackSnapshot?.musicThere(movingSong: String?): MusicThere {
    val song = this?.songThere()
    return when {
        this == null || (song == null && queueSongIds.isEmpty()) -> MusicThere.Nothing
        song != null && song == movingSong -> MusicThere.Same(isPlaying)
        else -> {
            val queued = queueTracks.firstOrNull { it.songId == song }?.title
            MusicThere.Own(listOf(title, queued).firstOrNull { !it.isNullOrBlank() }, isPlaying)
        }
    }
}

/** The song that gives way when the listener agrees to a move. Empty for a queue without one. */
internal fun FfiPlaybackSnapshot.givesWay(): String = songThere().orEmpty()

/**
 * A device that was tapped and has music of its own. Nothing moves before the listener says which
 * music should play there.
 */
data class MoveQuestion(val deviceId: String, val held: FfiPlaybackSnapshot)

/** The other end of a move. The name is kept for the words, the device can leave the list. */
data class MoveEnd(val deviceId: String, val name: String)

/** A move of the music, by the same rules as `lib/shared/src/device_move.rs`. */
data class DeviceMove(
    val id: String,
    /** Where the music was, null for this device. */
    val from: MoveEnd?,
    /** Where it goes, null for this device. */
    val to: MoveEnd?,
    val songId: String?,
    val title: String?,
    /** It played when it left. A paused song stays paused. */
    val playing: Boolean,
    val positionMs: Long,
    val askedAtMs: Long,
    /** False once nobody answered. Nothing starts by itself then, and a late answer still counts. */
    val isMoving: Boolean = true,
    /** The attempts before this one, for the same song to the same device. */
    val earlier: List<String> = emptyList(),
) {
    fun again(id: String, nowMs: Long) =
        copy(id = id, earlier = earlier + this.id, isMoving = true, askedAtMs = nowMs)

    fun isAnsweredBy(receipt: FfiMoveReceipt?): Boolean =
        receipt != null && receipt.settled && (receipt.moveId == id || receipt.moveId in earlier)

    /**
     * [said] came from the device itself just now, not from a list. A device that knows about
     * receipts is taken at its word, for an older one the song that was sent has to be there.
     */
    fun confirmedBy(deviceId: String, said: FfiPlaybackSnapshot): Boolean = to?.deviceId == deviceId &&
        if (said.receipt != null) {
            isAnsweredBy(said.receipt)
        } else {
            songId != null && said.songThere() == songId && said.isPlaying == playing
        }
}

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

    private val _confirmed = MutableSharedFlow<MoveEnd>(extraBufferCapacity = 4)

    /** The device that has the music now. */
    val confirmed: SharedFlow<MoveEnd> = _confirmed.asSharedFlow()

    /** Asked after the music has paused here. */
    fun ask(move: DeviceMove) {
        askWhich(null)
        _open.value = move
        scope.launch {
            delay(MOVE_ANSWER_MS)
            unanswered(move.id)
        }
    }

    /** The message did not leave, the other device is gone or its time is over. */
    fun unanswered(id: String) = _open.update { if (it?.id == id) it.copy(isMoving = false) else it }

    /** The listener chose something else. No answer counts any more. */
    fun forget() {
        askWhich(null)
        _open.value = null
    }

    /** A device tells what it plays. */
    fun heard(deviceId: String, said: FfiPlaybackSnapshot) {
        _open.value?.takeIf { it.confirmedBy(deviceId, said) }?.let(::confirm)
    }

    /**
     * The server tells who is there. It only repeats what it believes, so nothing but a receipt
     * counts in it. An empty list only means that the connection is new.
     */
    fun listed(state: FfiConnectState) {
        val move = _open.value ?: return
        val to = move.to ?: return
        if (!state.connected || state.devices.isEmpty()) return
        if (state.devices.none { it.deviceId == to.deviceId }) return unanswered(move.id)
        if (move.isAnsweredBy(state.snapshotOf(to.deviceId)?.receipt)) confirm(move)
    }

    private fun confirm(move: DeviceMove) {
        val to = move.to ?: return
        scope.launch {
            if (move.isMoving) delay((MOVE_SHOWN_MS - (clock() - move.askedAtMs)).coerceAtLeast(0L))
            val open = _open.value
            if (open?.id == move.id && _open.compareAndSet(open, null)) _confirmed.emit(to)
        }
    }
}

/** The moves that arrive at this device, and what it answers. */
internal class MoveArrivals {
    private data class Arrival(
        val moveId: String?,
        val songId: String?,
        val playing: Boolean,
        val settled: Boolean = false,
    )

    private var last: Arrival? = null

    /** Music arrives. False when it is the same move once more, which must not start the song again. */
    @Synchronized
    fun take(moveId: String?, sent: FfiPlaybackSnapshot): Boolean {
        if (moveId != null && last?.moveId == moveId) return false
        last = Arrival(moveId, sent.songThere(), sent.isPlaying)
        return true
    }

    /**
     * What goes into every state of this device. [playing] means that the song can be heard, [held]
     * that it is loaded and paused. Other music that plays meanwhile is no answer.
     */
    @Synchronized
    fun answer(songId: String?, playing: Boolean, held: Boolean): FfiMoveReceipt? {
        val before = last ?: return null
        val settles = before.songId != null && before.songId == songId && (playing || (held && !before.playing))
        val now = before.copy(settled = before.settled || settles)
        last = now
        val moveId = now.moveId ?: return null
        return FfiMoveReceipt(moveId, now.settled).takeIf { now.settled || !playing }
    }

    @Synchronized
    fun forget() {
        last = null
    }
}
