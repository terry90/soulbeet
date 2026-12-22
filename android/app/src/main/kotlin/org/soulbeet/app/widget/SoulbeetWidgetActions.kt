package org.soulbeet.app.widget

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import android.view.KeyEvent
import androidx.annotation.OptIn
import androidx.glance.GlanceId
import androidx.glance.action.ActionParameters
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.state.getAppWidgetState
import androidx.glance.state.PreferencesGlanceStateDefinition
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaButtonReceiver
import androidx.media3.session.MediaController
import androidx.media3.session.SessionToken
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.guava.await
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.ui.components.DOUBLE_PRESS_MS
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SoulbeetWorkScheduler

@OptIn(UnstableApi::class)
private suspend fun withWidgetMediaController(
    context: Context,
    block: suspend (MediaController) -> Unit,
): Boolean = withContext(Dispatchers.Main) {
    val token = SessionToken(context, ComponentName(context, SoulbeetMediaLibraryService::class.java))
    val future = MediaController.Builder(context, token).buildAsync()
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

class WidgetPlayPauseAction : ActionCallback {
    @OptIn(UnstableApi::class)
    override suspend fun onAction(
        context: Context,
        glanceId: GlanceId,
        parameters: ActionParameters,
    ) {
        val handled = withWidgetMediaController(context) { controller ->
            if (controller.isPlaying || controller.playWhenReady) {
                controller.pause()
            } else {
                playFromWidget(context, controller)
            }
        }
        if (!handled) {
            triggerMediaButtonPlay(context)
        }
    }
}

/** Retry, and Pause while the song loads again. The end of a double tap does not pause it. */
class WidgetRetryAction : ActionCallback {
    override suspend fun onAction(
        context: Context,
        glanceId: GlanceId,
        parameters: ActionParameters,
    ) {
        val again = SystemClock.uptimeMillis() - pressedAtMs < DOUBLE_PRESS_MS
        val handled = withWidgetMediaController(context) { controller ->
            if (!controller.playWhenReady) {
                pressedAtMs = SystemClock.uptimeMillis()
                playFromWidget(context, controller)
            } else if (!again) {
                controller.pause()
            }
        }
        if (!handled) triggerMediaButtonPlay(context)
    }

    private companion object {
        @Volatile
        var pressedAtMs = -DOUBLE_PRESS_MS
    }
}

private fun playFromWidget(context: Context, controller: MediaController) {
    if (controller.mediaItemCount > 0) {
        if (controller.playbackState == Player.STATE_IDLE) {
            controller.prepare()
        }
        controller.play()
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
        withWidgetMediaController(context) { controller ->
            val nextIdx = controller.nextMediaItemIndex
            if (nextIdx != C.INDEX_UNSET) {
                controller.seekTo(nextIdx, C.TIME_UNSET)
            }
        }
    }
}

class WidgetContextAction : ActionCallback {
    @OptIn(UnstableApi::class)
    override suspend fun onAction(
        context: Context,
        glanceId: GlanceId,
        parameters: ActionParameters,
    ) {
        val persistedSnapshot = runCatching {
            val prefs = getAppWidgetState(
                context = context,
                definition = PreferencesGlanceStateDefinition,
                glanceId = glanceId,
            )
            SoulbeetWidgetPrefs.readSnapshot(prefs)
        }.getOrNull()

        val liveState = SoulbeetMediaRepository.shared.playbackState.value
        val liveTrackId = liveState.currentTrackId?.takeIf { it.isNotBlank() }
        val persistedTrackId = persistedSnapshot?.trackId?.takeIf { it.isNotBlank() }

        if (liveTrackId != null && (persistedTrackId == null || liveTrackId == persistedTrackId)) {
            val command = if (liveState.isPendingDiscovery) {
                AutoCustomActions.COMMAND_KEEP_DISCOVERY
            } else {
                AutoCustomActions.COMMAND_STAR_TOGGLE
            }
            val handled = withWidgetMediaController(context) { controller ->
                runCatching {
                    val args = Bundle().apply { putString(AutoBrowseTree.EXTRA_TRACK_ID, liveTrackId) }
                    controller.sendCustomCommand(command, args).await()
                }
            }
            if (handled) return
        }

        // Process-death fallback: enqueue directly on CoreClient using persisted widget snapshot.
        val snapshot = persistedSnapshot ?: return
        if (snapshot.trackId.isBlank()) return

        val updatedSnapshot = withContext(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.awaitOrNull() ?: return@withContext null
            if (snapshot.isPendingDiscovery) {
                val discoveryId = runCatching {
                    core.listDiscoveryTriage(pendingOnly = true)
                        .firstOrNull { it.songId == snapshot.trackId }
                        ?.id
                }.getOrNull()
                val enqueued = runCatching {
                    core.enqueueMutation(
                        FfiOutboxMutation.Keep(
                            songId = snapshot.trackId,
                            discoveryTrackId = discoveryId,
                            targetFolderId = null,
                        ),
                    )
                }.isSuccess
                if (!enqueued) return@withContext null
                snapshot.copy(isPendingDiscovery = false)
            } else {
                val newStarred = !snapshot.isStarred
                val mutation = if (newStarred) {
                    FfiOutboxMutation.Star(songId = snapshot.trackId, discoveryTrackId = null)
                } else {
                    FfiOutboxMutation.Unstar(songId = snapshot.trackId, discoveryTrackId = null)
                }
                val enqueued = runCatching { core.enqueueMutation(mutation) }.isSuccess
                if (!enqueued) return@withContext null
                snapshot.copy(isStarred = newStarred)
            }
        } ?: return

        runCatching {
            SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(context.applicationContext ?: context)
        }
        SoulbeetWidgetUpdater.pushSnapshot(
            context = context,
            snapshot = updatedSnapshot,
            preserveTrackIfEmpty = false,
        )
    }
}
