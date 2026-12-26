package org.soulbeet.app

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDeviceTap
import org.soulbeet.core.FfiMusicThere as MusicThere
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.moveAgain
import org.soulbeet.core.musicThere
import org.soulbeet.core.newMove
import org.soulbeet.core.newMoveId
import org.soulbeet.core.onDeviceTap
import org.soulbeet.core.songThere
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackNotice

/**
 * A song plays or will as soon as it is loaded, also while it is tried again. Waiting for songs that
 * Endless still looks up is not playing.
 */
internal val MediaPlaybackUiState.playsSong: Boolean
    get() = isPlaying || (
        playWhenReady && (isBuffering || isSeekPending || notice == PlaybackNotice.Trying || notice == PlaybackNotice.Retrying)
        )

/** What the phone does for a move. Everything else is written in [MusicMover]. */
internal interface MovingPhone {
    val deviceId: String
    val controlledId: String?
    val controlledName: String?
    val connectState: FfiConnectState?
    val isOffline: Boolean

    /** How the listener reads the name of a device, with a number if another one has the same. */
    fun nameOf(device: FfiConnectDevice): String

    /** What the phone shows, its own music or that of the device it controls. */
    fun musicNow(): FfiPlaybackSnapshot

    /** What the phone holds itself, also while it shows another device. */
    fun ownMusic(): FfiPlaybackSnapshot

    /** See [playsSong], for its own player. */
    val isPlayingHere: Boolean

    /**
     * Returns when the phone is silent, and music that is still looked up for it does not start any
     * more. The song, its place and the queue stay. False if it is not silent.
     */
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

    /** Neither the controlled device nor the one that plays takes the controls of the phone by itself again. */
    fun keepOut()

    /** Control ends, and the music plays or waits here, by the road of music that another device sent. */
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
            ?.let { MoveEnd(deviceId, phone.nameOf(it)) }

    private fun newId() = newMoveId(phone.deviceId, wallClock())

    private fun now() = moves.clock().toULong()

    private val isBusy get() = preparing || moves.open.value?.isMoving == true

    val hasPendingMove get() = preparing || moves.open.value != null || moves.question.value != null

    /**
     * [replaces] is what the listener agreed to lose there, see [givesWay]. Anything else that is
     * there by now opens the question.
     */
    fun moveTo(targetId: String, replaces: String? = null) {
        if (targetId == phone.deviceId) return bringHere(replaces)
        val controlled = phone.controlledId
        if (isBusy || targetId.isBlank() || targetId == controlled) return
        val shown = phone.musicNow()
        val devices = phone.connectState?.takeIf { it.connected && !phone.isOffline }?.devicesWithMusic().orEmpty()
        val to = endOf(targetId)
        when (onDeviceTap(targetId, devices, songThere(shown))) {
            FfiDeviceTap.CONTROL -> return phone.control(targetId)
            FfiDeviceTap.ASK -> {
                val held = devices.firstNotNullOfOrNull { it.snapshot?.takeIf { _ -> it.deviceId == targetId } }
                if (held != null && to != null && asksFirst(to, held, replaces)) return
            }
            FfiDeviceTap.MOVE -> Unit
            FfiDeviceTap.NOTHING -> {
                val known = to ?: moves.question.value?.device?.takeIf { it.deviceId == targetId }
                moves.askWhich(null)
                return phone.saysNotReached(known?.name ?: phone.connectState.nameOf(targetId))
            }
        }
        to ?: return
        // Music that waits for a device that did not answer still plays for the listener.
        val playing = moves.open.value?.playing
            ?: (shown.isPlaying || (controlled == null && phone.isPlayingHere))
        val from = controlled?.let { MoveEnd(it, phone.controlledName.orEmpty()) }
        send(to, playing) { sent -> newMove(newId(), from, to, sent, now()) }
    }

    /** The listener asks once more after a move that nobody answered. */
    fun moveAgain() {
        val open = moves.open.value?.takeUnless { isBusy } ?: return
        // The listener has agreed already, and the other device may have paused by now.
        val to = open.to ?: return bring(phone.ownMusic().givesWay(), open.playing)
        if (phone.isOffline || endOf(to.deviceId) == null) return phone.saysNotReached(to.name)
        send(to, open.playing) { moveAgain(open, newId(), now()) }
    }

    private fun send(to: MoveEnd, playing: Boolean, move: (FfiPlaybackSnapshot) -> DeviceMove) {
        preparing = true
        scope.launch {
            try {
                val controlled = phone.controlledId
                // While another device is controlled, the server pauses that one.
                if (controlled == null && !phone.pauseHere()) return@launch phone.saysNotReached(to.name)
                val sendIt: suspend (FfiPlaybackSnapshot) -> Unit = { music ->
                    // Paused by now, but it goes there as it was.
                    val sent = music.copy(isPlaying = playing, receipt = null)
                    val asked = move(sent)
                    phone.musicChosen()
                    moves.ask(asked)
                    preparing = false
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
    private fun asksFirst(device: MoveEnd, held: FfiPlaybackSnapshot, replaces: String?): Boolean {
        if (replaces == held.givesWay()) return false
        moves.askWhich(MoveQuestion(device, held))
        return true
    }

    /**
     * Brings the music of the controlled device here, or of the one that plays. The phone shows that
     * device until its music arrives.
     */
    fun bringHere(replaces: String? = null) = bring(replaces, played = null)

    /** [played] is what the listener heard when this was asked for the first time. */
    private fun bring(replaces: String?, played: Boolean?) {
        if (isBusy) return
        val state = phone.connectState
        val active = state?.activeDeviceId?.takeIf { it != phone.deviceId }
        // A controlled device can be away, its name and its music are still on the screen.
        val from = phone.controlledId?.let { MoveEnd(it, phone.controlledName.orEmpty()) }
            ?: active?.let(::endOf) ?: return
        val shown = if (phone.controlledId != null) phone.musicNow() else state?.snapshotOf(from.deviceId)
        val song = shown?.let(::songThere) ?: return phone.letGo()
        val music = shown.copy(isPlaying = played ?: shown.isPlaying, receipt = null)
        val own = phone.ownMusic().asListed(phone.deviceId, state)
        val here = MoveEnd(phone.deviceId, "")
        if (musicThere(own, song) is MusicThere.Own && asksFirst(here, own, replaces)) return
        if (active != from.deviceId) {
            // `ClaimActive` would bring the music of the active device, not the one that is shown.
            return phone.takeMusic(from.deviceId, music)
        }
        phone.keepOut()
        val move = newMove(newId(), from, null, music, now())
        phone.musicChosen()
        moves.ask(move)
        scope.launch { tell(move.id) { it.connectClaimActive() } }
    }
}

private fun FfiConnectState?.nameOf(deviceId: String) =
    this?.devices?.firstOrNull { it.deviceId == deviceId }?.name.orEmpty()
