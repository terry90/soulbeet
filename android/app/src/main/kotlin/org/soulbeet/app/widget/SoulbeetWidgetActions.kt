package org.soulbeet.app.widget

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import android.view.KeyEvent
import android.widget.Toast
import androidx.annotation.OptIn
import androidx.glance.GlanceId
import androidx.glance.action.ActionParameters
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.state.getAppWidgetState
import androidx.glance.state.PreferencesGlanceStateDefinition
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaButtonReceiver
import androidx.media3.session.MediaController
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionResult
import androidx.media3.session.SessionToken
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.guava.await
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.ControlledPlayer
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.MediaControllerBridge
import org.soulbeet.app.SongDecision
import org.soulbeet.app.SoulbeetApplication
import org.soulbeet.app.ui.components.DOUBLE_PRESS_MS
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.R as MediaR
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SoulbeetWorkScheduler

@OptIn(UnstableApi::class)
private suspend fun withWidgetMediaController(
    context: Context,
    block: suspend (MediaController) -> Unit,
): Boolean = withContext(Dispatchers.Main) {
    // Glance can pass a broadcast receiver context, which cannot bind to the media service.
    val app = context.applicationContext
    val token = SessionToken(app, ComponentName(app, SoulbeetMediaLibraryService::class.java))
    val future = MediaController.Builder(app, token).buildAsync()
    val controller = withTimeoutOrNull(4_000L) {
        runCatching { future.await() }.getOrNull()
    }
    if (controller == null) {
        MediaController.releaseFuture(future)
        return@withContext false
    }
    try {
        block(controller)
        true
    } finally {
        MediaController.releaseFuture(future)
    }
}

private suspend fun shownBy(context: Context, glanceId: GlanceId): WidgetPlaybackSnapshot? = runCatching {
    SoulbeetWidgetPrefs.readSnapshot(getAppWidgetState(context, PreferencesGlanceStateDefinition, glanceId))
}.getOrNull()

/**
 * Presses a button of the device under control. False only when the widget shows a song of this phone:
 * nothing starts here for a song of another device, also when control has just ended.
 */
private suspend fun pressedThere(
    context: Context,
    glanceId: GlanceId,
    press: suspend ControlledPlayer.() -> Unit,
): Boolean {
    val there = ControlledPlayer.current.value
    if (there != null) {
        withContext(Dispatchers.Main) { there.press() }
        return true
    }
    val name = shownBy(context, glanceId)?.deviceName.orEmpty()
    if (name.isNotBlank()) openNotReached(context, name) else ControlledPlayer.showNotReached(false)
    return name.isNotBlank()
}

/** Nobody knows the device of the widget any more. The app opens and says that nothing was changed. */
private suspend fun openNotReached(context: Context, deviceName: String) {
    val app = context.applicationContext as? SoulbeetApplication
    if (app != null) return app.connectController.controlled.openNotReached(deviceName)
    ControlledPlayer.showNotReached(true)
    SoulbeetWidgetUpdater.pushCurrentStateOnce(context)
    context.startActivity(openPlayerIntent(context, hasSong = true))
}

class WidgetPlayPauseAction : ActionCallback {
    @OptIn(UnstableApi::class)
    override suspend fun onAction(
        context: Context,
        glanceId: GlanceId,
        parameters: ActionParameters,
    ) {
        val pause = parameters[WidgetSong.PLAYING]
        if (pressedThere(context, glanceId) { playPause(!(pause ?: (playback.isPlaying && !away))) }) return
        playPauseHere(context, pause)
    }
}

/** Retry, and Pause while the song loads again. The end of a double tap does not pause it. */
class WidgetRetryAction : ActionCallback {
    override suspend fun onAction(
        context: Context,
        glanceId: GlanceId,
        parameters: ActionParameters,
    ) {
        // Only a song of this phone can be tried again.
        if (pressedThere(context, glanceId) {}) return
        playPauseHere(context, parameters[WidgetSong.PLAYING], retry = true)
    }
}

@Volatile
private var retriedAtMs = -DOUBLE_PRESS_MS

/** Only older widgets without a button state toggle whatever the player is doing now. */
private suspend fun playPauseHere(context: Context, pause: Boolean?, retry: Boolean = false) {
    val again = retry && SystemClock.uptimeMillis() - retriedAtMs < DOUBLE_PRESS_MS
    val handled = withWidgetMediaController(context) { controller ->
        val active = MediaControllerBridge.isPlayingOrStarting(controller)
        if (pause ?: active) {
            if (controller.playWhenReady && !again) controller.pause()
        } else if (!active) {
            if (retry) retriedAtMs = SystemClock.uptimeMillis()
            playFromWidget(context, controller)
        }
    }
    if (!handled && pause != true) triggerMediaButtonPlay(context)
}

private fun playFromWidget(context: Context, controller: MediaController) {
    if (controller.mediaItemCount > 0) {
        MediaControllerBridge.prepareAndPlayFromCurrentState(controller)
    } else {
        // Cold-start playback resumption via Media3 MediaButtonReceiver
        triggerMediaButtonPlay(context)
    }
}

@OptIn(UnstableApi::class)
private fun triggerMediaButtonPlay(context: Context) {
    val intent = Intent(Intent.ACTION_MEDIA_BUTTON).apply {
        component = ComponentName(context, MediaButtonReceiver::class.java)
        putExtra(
            Intent.EXTRA_KEY_EVENT,
            KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_MEDIA_PLAY),
        )
    }
    runCatching { context.sendBroadcast(intent) }
}

class WidgetNextAction : ActionCallback {
    override suspend fun onAction(
        context: Context,
        glanceId: GlanceId,
        parameters: ActionParameters,
    ) {
        val songId = parameters[WidgetSong.TRACK_ID]
        val remote = pressedThere(context, glanceId) {
            if (songId == null || playback.currentTrackId == songId) next()
        }
        if (remote) return
        withWidgetMediaController(context) { controller ->
            if (songId == null || controller.currentMediaItem?.let(AutoBrowseTree::resolveTrackId) == songId) {
                controller.seekToNextMediaItem()
            }
        }
    }
}

/** The song the pressed button belonged to. Another one may play by now. */
object WidgetSong {
    val TRACK_ID = ActionParameters.Key<String>("track_id")
    val PLAYING = ActionParameters.Key<Boolean>("playing")
    val PENDING = ActionParameters.Key<Boolean>("pending")
    val STARRED = ActionParameters.Key<Boolean>("starred")
    val SEASONAL = ActionParameters.Key<Boolean>("seasonal")
}

/** Keep for a Discovery song, the heart for a song of the library. */
class WidgetContextAction : ActionCallback {
    override suspend fun onAction(
        context: Context,
        glanceId: GlanceId,
        parameters: ActionParameters,
    ) {
        val songId = parameters[WidgetSong.TRACK_ID].orEmpty()
        val pending = parameters[WidgetSong.PENDING] ?: false
        val starred = parameters[WidgetSong.STARRED] ?: false
        val isDone = decideFromWidget(
            context = context,
            glanceId = glanceId,
            songId = songId,
            command = if (pending) AutoCustomActions.COMMAND_KEEP_DISCOVERY else AutoCustomActions.COMMAND_STAR_TOGGLE,
            decision = if (pending) SongDecision.KEEP else SongDecision.FAVORITE,
            stillAsShown = { it.isPendingDiscovery == pending && (pending || it.isStarred == starred) },
            mutation = { discoveryId ->
                when {
                    pending -> FfiOutboxMutation.Keep(songId, discoveryId, targetFolderId = null)
                    starred -> FfiOutboxMutation.Unstar(songId, discoveryTrackId = null)
                    else -> FfiOutboxMutation.Star(songId, discoveryTrackId = null)
                }
            },
            after = {
                if (pending) it.copy(isPendingDiscovery = false)
                else it.copy(isStarred = !starred, isSeasonal = it.isSeasonal && starred)
            },
        )
        if (isDone && !pending && !starred && parameters[WidgetSong.SEASONAL] == true) {
            val words = LocalizedContext.wrapSaved(context).getString(MediaR.string.auto_starred_and_added)
            withContext(Dispatchers.Main) { Toast.makeText(context, words, Toast.LENGTH_SHORT).show() }
        }
    }
}

/** Drops the Discovery song. The widget has no Undo. */
class WidgetDropAction : ActionCallback {
    override suspend fun onAction(
        context: Context,
        glanceId: GlanceId,
        parameters: ActionParameters,
    ) {
        val songId = parameters[WidgetSong.TRACK_ID].orEmpty()
        // The heart of the song before stood in the same place a moment ago.
        if (!SoulbeetWidgetUpdater.takesDrop()) return
        decideFromWidget(
            context = context,
            glanceId = glanceId,
            songId = songId,
            command = AutoCustomActions.COMMAND_DROP_DISCOVERY,
            decision = SongDecision.DROP,
            stillAsShown = { it.isPendingDiscovery },
            // Without its row in Discovery the song is decided already.
            mutation = { discoveryId ->
                discoveryId?.let { FfiOutboxMutation.Drop(songId, it, confirmDelete = false) }
            },
            after = { WidgetPlaybackSnapshot(isSignedIn = it.isSignedIn, offersDrop = it.offersDrop) },
        )
    }
}

/** The screen may show a decision for the other device a moment after the press. */
private const val SHOWN_WITHIN_MS = 1_000L

/** Sends the decision to the player, or writes it down when the app does not run. False when it did not count. */
@OptIn(UnstableApi::class)
private suspend fun decideFromWidget(
    context: Context,
    glanceId: GlanceId,
    songId: String,
    command: SessionCommand,
    decision: SongDecision,
    stillAsShown: (MediaPlaybackUiState) -> Boolean,
    mutation: (discoveryId: String?) -> FfiOutboxMutation?,
    after: (WidgetPlaybackSnapshot) -> WidgetPlaybackSnapshot,
): Boolean {
    if (songId.isBlank()) return false
    ControlledPlayer.current.value?.let { there ->
        fun waits(playback: MediaPlaybackUiState) = playback.currentTrackId == songId && stillAsShown(playback)
        val song = there.playback.takeIf(::waits) ?: return false
        withContext(Dispatchers.Main) { there.decide(DecisionSong.of(song), decision) }
        return withTimeoutOrNull(SHOWN_WITHIN_MS) {
            ControlledPlayer.current.first { it == null || !waits(it.playback) }
        } != null
    }
    val shown = shownBy(context, glanceId)
    val deviceName = shown?.deviceName.orEmpty()
    val playedHere = deviceName.isBlank()
    // A song that is dropped has to leave the queue of the device as well.
    if (!playedHere && decision == SongDecision.DROP) {
        openNotReached(context, deviceName)
        return false
    }
    val live = SoulbeetMediaRepository.shared.playbackState.value
    if (playedHere) ControlledPlayer.showNotReached(false)
    if (playedHere && !live.currentTrackId.isNullOrBlank()) {
        if (live.currentTrackId != songId || !stillAsShown(live)) return false
        var isDone = false
        val handled = withWidgetMediaController(context) { controller ->
            runCatching {
                val args = Bundle().apply { putString(AutoBrowseTree.EXTRA_TRACK_ID, songId) }
                isDone = controller.sendCustomCommand(command, args).await().resultCode == SessionResult.RESULT_SUCCESS
            }
        }
        if (handled) return isDone
    }

    if (shown?.trackId != songId) return false
    val written = withContext(Dispatchers.IO) {
        val core = SoulbeetCoreProvider.awaitOrNull() ?: return@withContext false
        val discoveryId = if (shown.isPendingDiscovery) {
            runCatching { core.listDiscoveryTriage(pendingOnly = true) }.getOrNull()
                ?.firstOrNull { it.songId == songId }?.id
        } else {
            null
        }
        val change = mutation(discoveryId) ?: return@withContext false
        runCatching { core.enqueueMutation(change) }.isSuccess
    }
    if (!written) {
        if (!playedHere) openNotReached(context, deviceName)
        return false
    }
    runCatching {
        SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(context.applicationContext ?: context)
    }
    ControlledPlayer.showNotReached(false)
    val decided = after(shown).copy(notReached = false)
    SoulbeetWidgetUpdater.pushSnapshot(context = context, snapshot = decided, preserveTrackIfEmpty = false)
    return true
}
