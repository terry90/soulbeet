package org.soulbeet.media

import android.app.PendingIntent
import android.content.Context
import android.os.Bundle
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.DeviceInfo
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import androidx.media3.common.util.UnstableApi
import androidx.media3.common.util.Util
import androidx.media3.session.CommandButton
import androidx.media3.session.MediaSession
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionCommands
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.ListenableFuture

/** What another device plays while this phone controls it. */
class ElsewherePlayback(
    val song: MediaPlaybackUiState,
    /** Where it plays and who sings. The system draws no line of its own for the device. */
    val line: String,
    val volume: Float,
    val positionMs: () -> Long,
    val act: (ElsewhereAct) -> Unit,
    val muted: Boolean = false,
)

sealed interface ElsewhereAct {
    /** What only the notification and the lock screen offer, the widget does not. */
    sealed interface OnLockScreen : ElsewhereAct

    /** As the button said, not the other way round: two presses on Pause are one. */
    data class Play(val on: Boolean) : OnLockScreen
    data object Previous : OnLockScreen
    data class SeekTo(val positionMs: Long) : OnLockScreen
    data class Volume(val volume: Float) : OnLockScreen
    data class Mute(val muted: Boolean) : OnLockScreen
    data object Next : ElsewhereAct
    data object Keep : ElsewhereAct
    data object Drop : ElsewhereAct
    data object Favorite : ElsewhereAct
}

/** A session of its own for that device: the one of this phone keeps its paused song and its queue. */
@OptIn(UnstableApi::class)
internal class ElsewhereSession(private val context: Context, private var there: ElsewherePlayback, openApp: PendingIntent?) {
    private val player = ElsewherePlayer(there, CoverArtContentProvider.authorityFor(context))
    private var buttons = buttonsOf(there)

    /** The seasonal song whose heart was pressed here, until the device shows it. */
    private var joining: String? = null

    private val callback = object : MediaSession.Callback {
        override fun onConnect(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
        ): MediaSession.ConnectionResult = MediaSession.ConnectionResult.AcceptedResultBuilder(session)
            .setAvailableSessionCommands(commands())
            .setCustomLayout(buttons.map { it.first })
            .build()

        // A button that was drawn for an earlier song is none of these any more.
        override fun onCustomCommand(
            session: MediaSession,
            controller: MediaSession.ControllerInfo,
            customCommand: SessionCommand,
            args: Bundle,
        ): ListenableFuture<SessionResult> {
            val act = buttons.firstOrNull { it.first.sessionCommand == customCommand }?.second
            val shown = there.song
            if (act == ElsewhereAct.Favorite && shown.isSeasonal && !shown.isStarred) joining = shown.currentTrackId
            act?.let(there.act)
            return Futures.immediateFuture(
                SessionResult(if (act != null) SessionResult.RESULT_SUCCESS else SessionError.ERROR_INVALID_STATE),
            )
        }
    }

    val session: MediaSession = MediaSession.Builder(context, player)
        .setId("elsewhere")
        .setCallback(callback)
        .apply { openApp?.let(::setSessionActivity) }
        .build()

    val isPlaying get() = there.song.isPlaying

    fun show(now: ElsewherePlayback) {
        val changed = now.song.toTrackActionContext() != there.song.toTrackActionContext() ||
            now.song.librarySecondaryAction != there.song.librarySecondaryAction
        if (now.song.currentTrackId != there.song.currentTrackId) player.said.forget()
        there = now
        player.show(now)
        if (!changed) return
        if (joining != null && joining == now.song.currentTrackId && now.song.isStarred) {
            joining = null
            player.said.say(LocalizedContext.wrapSaved(context).getString(R.string.auto_starred_and_added))
        }
        buttons = buttonsOf(now)
        val layout = buttons.map { it.first }
        for (controller in session.connectedControllers) {
            session.setAvailableCommands(controller, commands(), player.availableCommands)
            session.setCustomLayout(controller, layout)
        }
        session.setCustomLayout(layout)
    }

    fun release() {
        session.release()
        player.release()
    }

    private fun commands(): SessionCommands = SessionCommands.Builder()
        .apply { buttons.forEach { (button, _) -> button.sessionCommand?.let(::add) } }
        .build()

    /** The buttons of the player here that a song on another device has too. */
    private fun buttonsOf(there: ElsewherePlayback): List<Pair<CommandButton, ElsewhereAct>> {
        val song = there.song.toTrackActionContext() ?: return emptyList()
        val words = LocalizedContext.wrapSaved(context)
        return AutoCustomActions.buildCustomLayout(song, there.song.librarySecondaryAction, allowRadio = false, words) {
            SessionCommand("${it.customAction}/${song.trackId}/${song.isStarred}", Bundle.EMPTY)
        }.mapNotNull { button ->
            val act = when (button.sessionCommand?.customAction?.substringBefore('/')) {
                AutoCustomActions.ACTION_KEEP_DISCOVERY -> ElsewhereAct.Keep
                AutoCustomActions.ACTION_DROP_DISCOVERY -> ElsewhereAct.Drop
                AutoCustomActions.ACTION_STAR_TOGGLE -> ElsewhereAct.Favorite
                else -> return@mapNotNull null
            }
            button to act
        }
    }
}

/** Shows what the other device says and sends it every press. It never plays anything itself. */
@OptIn(UnstableApi::class)
internal class ElsewherePlayer(
    private var there: ElsewherePlayback,
    private val artAuthority: String,
) : SimpleBasePlayer(Looper.getMainLooper()) {
    /** What a press here has done. */
    val said = PassingWords { invalidateState() }

    fun show(now: ElsewherePlayback) {
        there = now
        invalidateState()
    }

    override fun getState(): State {
        val song = there.song
        val id = song.currentTrackId?.takeIf { it.isNotBlank() }
        val state = State.Builder()
            .setAvailableCommands(if (id != null) COMMANDS else NOTHING_PLAYS)
            .setDeviceInfo(DeviceInfo.Builder(DeviceInfo.PLAYBACK_TYPE_REMOTE).setMaxVolume(LOUDEST).build())
            .setIsDeviceMuted(there.muted)
            .setDeviceVolume((there.volume * LOUDEST).toInt().coerceIn(0, LOUDEST))
        val metadata = MediaMetadata.Builder()
            .setTitle(song.title)
            .setArtist((said.text ?: there.line).takeIf { it.isNotBlank() })
            .setArtworkUri(song.coverArtId?.takeIf { it.isNotBlank() }?.let { CoverArtContentProvider.uriFor(artAuthority, it) })
            .build()
        val item = MediaItemData.Builder(id.orEmpty())
            .setMediaItem(MediaItem.Builder().setMediaId(id.orEmpty()).setMediaMetadata(metadata).build())
            .setIsSeekable(song.durationMs > 0)
            .setDurationUs(if (song.durationMs > 0) Util.msToUs(song.durationMs) else C.TIME_UNSET)
            .build()
        return state
            .setPlaylist(listOf(item))
            .setPlaybackState(Player.STATE_READY)
            .setPlayWhenReady(song.isPlaying, Player.PLAY_WHEN_READY_CHANGE_REASON_REMOTE)
            .setContentPositionMs(
                if (song.isPlaying) PositionSupplier.getExtrapolating(there.positionMs(), 1f)
                else PositionSupplier.getConstant(there.positionMs()),
            )
            .build()
    }

    private fun send(act: ElsewhereAct): ListenableFuture<*> {
        there.act(act)
        return Futures.immediateVoidFuture()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean) = send(ElsewhereAct.Play(playWhenReady))

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int) = when (seekCommand) {
        Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> send(ElsewhereAct.Next)
        Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> send(ElsewhereAct.Previous)
        else -> send(ElsewhereAct.SeekTo(positionMs.coerceAtLeast(0L)))
    }

    override fun handleSetDeviceVolume(deviceVolume: Int, flags: Int) =
        send(ElsewhereAct.Volume(deviceVolume.toFloat() / LOUDEST))

    override fun handleSetDeviceMuted(muted: Boolean, flags: Int) = send(ElsewhereAct.Mute(muted))

    override fun handleIncreaseDeviceVolume(flags: Int) = handleSetDeviceVolume(volumeAfter(STEP), flags)

    override fun handleDecreaseDeviceVolume(flags: Int) = handleSetDeviceVolume(volumeAfter(-STEP), flags)

    private fun volumeAfter(step: Int) = (deviceVolume + step).coerceIn(0, LOUDEST)

    override fun handleRelease(): ListenableFuture<*> = Futures.immediateVoidFuture()

    private companion object {
        const val LOUDEST = 100
        const val STEP = 5
        val NOTHING_PLAYS: Player.Commands = Player.Commands.Builder().addAll(
            Player.COMMAND_GET_CURRENT_MEDIA_ITEM,
            Player.COMMAND_GET_TIMELINE,
            Player.COMMAND_GET_METADATA,
            Player.COMMAND_GET_DEVICE_VOLUME,
            Player.COMMAND_SET_DEVICE_VOLUME_WITH_FLAGS,
            Player.COMMAND_ADJUST_DEVICE_VOLUME_WITH_FLAGS,
        ).build()
        val COMMANDS: Player.Commands = NOTHING_PLAYS.buildUpon().addAll(
            Player.COMMAND_PLAY_PAUSE,
            Player.COMMAND_SEEK_TO_NEXT,
            Player.COMMAND_SEEK_TO_PREVIOUS,
            Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
        ).build()
    }
}
