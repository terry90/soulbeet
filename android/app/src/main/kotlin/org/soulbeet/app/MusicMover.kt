package org.soulbeet.app

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.corebindings.CoreClient

/** What the phone does for a move. Everything else is written in [MusicMover]. */
internal interface MovingPhone {
    val deviceId: String
    val controlledId: String?
    val controlledName: String?
    val connectState: FfiConnectState?
    val isOffline: Boolean

    /** What the phone shows, its own music or that of the device it controls. */
    fun musicNow(): FfiPlaybackSnapshot

    /** What the phone holds itself, also while it shows another device. */
    fun ownMusic(): FfiPlaybackSnapshot

    /** Its own player plays, or will as soon as the song is loaded. */
    val isPlayingHere: Boolean

    /** Returns when the phone is silent. The song, its place and the queue stay. False if it is not. */
    suspend fun pauseHere(): Boolean

    /** The music of the phone, with what was heard so far. The count rests while [send] runs. */
    suspend fun handOver(send: suspend (FfiPlaybackSnapshot) -> Unit)

    /** The listener chose what plays, so songs that are still looked up must not start any more. */
    fun musicChosen()
    fun playHere()
    fun playThere(device: MoveEnd)
    fun control(deviceId: String)

    /** The controls come back to the music of the phone. Nothing moves. */
    fun letGo()

    /** The device must not take the controls of the phone by itself again. */
    fun keepOut(deviceId: String?)

    /** Plays or holds the music here, by the road of music that another device sent. */
    fun takeMusic(fromDeviceId: String, music: FfiPlaybackSnapshot)
    fun saysNotReached(deviceName: String)
}

/**
 * The listener moves the music. The phone says that it plays somewhere else only after that device
 * has answered. The same rules as `ui::MoveMusic` of the website and the desktop app.
 */
internal class MusicMover(
    private val scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val core: () -> CoreClient?,
    private val moves: DeviceMoves,
    private val phone: MovingPhone,
    private val wallClock: () -> Long = System::currentTimeMillis,
) {
    private var preparing = false

    private fun endOf(deviceId: String): MoveEnd? =
        phone.connectState?.takeIf { it.connected }?.devices?.firstOrNull { it.deviceId == deviceId }
            ?.let { MoveEnd(deviceId, it.name) }

    private var asked = 0

    // The same form as `new_move_id`, the server takes 64 characters.
    private fun newId() = "${wallClock().toString(16)}-${(asked++).toString(16)}-${phone.deviceId.takeLast(36)}"

    private val isBusy get() = preparing || moves.open.value?.isMoving == true

    /**
     * [replaces] is what the listener agreed to lose there, see [givesWay]. Anything else that is
     * there by now opens the question.
     */
    fun moveTo(targetId: String, replaces: String? = null) {
        if (targetId == phone.deviceId) return bringHere(replaces)
        val controlled = phone.controlledId
        if (isBusy || targetId.isBlank() || targetId == controlled) return
        val shown = phone.musicNow()
        val to = endOf(targetId)
        if (to == null || phone.isOffline) {
            return phone.saysNotReached(to?.name ?: phone.connectState.nameOf(targetId))
        }
        // There is nothing to move, so only the controls go there.
        if (shown.songThere() == null) return phone.control(targetId)
        if (asksFirst(targetId, phone.connectState?.snapshotOf(targetId), shown, replaces)) return
        // Music that waits for a device that did not answer still plays for the listener.
        val playing = moves.open.value?.playing
            ?: (shown.isPlaying || (controlled == null && phone.isPlayingHere))
        send(to, playing) { music ->
            DeviceMove(
                id = newId(),
                from = controlled?.let { MoveEnd(it, phone.controlledName.orEmpty()) },
                to = to,
                songId = music.songThere(),
                title = music.title?.takeIf { it.isNotBlank() },
                playing = playing,
                positionMs = music.positionMs.toLong(),
                askedAtMs = moves.clock(),
            )
        }
    }

    /** The listener asks once more after a move that nobody answered. */
    fun moveAgain() {
        val open = moves.open.value?.takeUnless { isBusy } ?: return
        // The listener has agreed already.
        val to = open.to ?: return bringHere(phone.ownMusic().givesWay())
        if (phone.isOffline || endOf(to.deviceId) == null) return phone.saysNotReached(to.name)
        send(to, open.playing) { open.again(newId(), moves.clock()) }
    }

    private fun send(to: MoveEnd, playing: Boolean, move: (FfiPlaybackSnapshot) -> DeviceMove) {
        preparing = true
        scope.launch {
            try {
                val controlled = phone.controlledId
                // While another device is controlled, the server pauses that one.
                if (controlled == null && !phone.pauseHere()) return@launch phone.saysNotReached(to.name)
                val sendIt: suspend (FfiPlaybackSnapshot) -> Unit = { music ->
                    val asked = move(music)
                    phone.musicChosen()
                    moves.ask(asked)
                    preparing = false
                    // Paused by now, but it goes there as it was.
                    val sent = music.copy(isPlaying = playing, receipt = null)
                    tell(asked.id) { it.connectTransferPlaybackTo(to.deviceId, sent, asked.id) }
                }
                if (controlled == null) phone.handOver(sendIt) else sendIt(phone.musicNow())
            } finally {
                preparing = false
            }
        }
    }

    private suspend fun tell(moveId: String, message: suspend (CoreClient) -> Unit) {
        val sent = runCatching { withContext(dispatcher()) { message(checkNotNull(core())) } }
        if (sent.isFailure) moves.unanswered(moveId)
    }

    /** The listener does not wait any longer: the music goes on where it was. */
    fun stay() {
        val open = moves.open.value ?: return
        moves.forget()
        open.from?.let(phone::playThere) ?: phone.playHere()
    }

    /** Opens the question if the listener has not agreed to lose what is there now. */
    private fun asksFirst(
        deviceId: String,
        held: FfiPlaybackSnapshot?,
        coming: FfiPlaybackSnapshot,
        replaces: String?,
    ): Boolean {
        if (held == null || held.musicThere(coming.songThere()) !is MusicThere.Own) return false
        if (replaces == held.givesWay()) return false
        moves.askWhich(MoveQuestion(deviceId, held))
        return true
    }

    /**
     * Brings the music of the controlled device here, or of the one that plays. The phone shows that
     * device until its music arrives.
     */
    fun bringHere(replaces: String? = null) {
        if (isBusy) return
        val state = phone.connectState
        val active = state?.activeDeviceId?.takeIf { it != phone.deviceId }
        // A controlled device can be away, its name and its music are still on the screen.
        val from = phone.controlledId?.let { MoveEnd(it, phone.controlledName.orEmpty()) }
            ?: active?.let(::endOf) ?: return
        val music = if (phone.controlledId != null) {
            phone.musicNow()
        } else {
            state?.snapshotOf(from.deviceId)
        }
        if (music?.songThere() == null) return phone.letGo()
        if (asksFirst(phone.deviceId, phone.ownMusic(), music, replaces)) return
        if (active != from.deviceId) {
            // `ClaimActive` would bring the music of the active device, not the one that is shown.
            phone.takeMusic(from.deviceId, music.copy(receipt = null))
            return phone.keepOut(active)
        }
        phone.keepOut(active)
        val move = DeviceMove(
            id = newId(),
            from = from,
            to = null,
            songId = music.songThere(),
            title = music.title,
            playing = music.isPlaying,
            positionMs = music.positionMs.toLong(),
            askedAtMs = moves.clock(),
        )
        phone.musicChosen()
        moves.ask(move)
        scope.launch { tell(move.id) { it.connectClaimActive() } }
    }
}

private fun FfiConnectState?.nameOf(deviceId: String) =
    this?.devices?.firstOrNull { it.deviceId == deviceId }?.name.orEmpty()
