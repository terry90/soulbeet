package org.soulbeet.app.tv

import android.content.Context
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.activeRemoteQueueRow
import org.soulbeet.app.hasTransferableContent
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.MediaPlaybackUiState

// Media3 can retain playWhenReady after the queue ends or the player fails.
internal val MediaPlaybackUiState.tvPlaybackActive: Boolean
    get() = isPlaying || (playWhenReady && (isBuffering || isSeekPending || (endlessEnabled && endlessLoading)))

internal data class TvHandoff(
    val deviceId: String,
    val deviceName: String,
    val snapshot: FfiPlaybackSnapshot,
    val platform: FfiDevicePlatform = FfiDevicePlatform.ANDROID,
) {
    private val item = activeRemoteQueueRow(snapshot)?.let { snapshot.queueTracks.getOrNull(it) }
    val title = snapshot.title.orEmpty().ifBlank { item?.title.orEmpty() }
    val artist = snapshot.artist.orEmpty().ifBlank { item?.artist.orEmpty() }
    val songId = snapshot.songId ?: item?.songId ?: snapshot.queueSongIds.getOrNull(snapshot.queueIndex.toInt())
    val coverArtId = snapshot.coverArtId ?: item?.coverArtId ?: songId

    fun matches(other: TvHandoff?) = other != null && deviceId == other.deviceId && songId == other.songId
}

internal val AppUiState.tvHandoff: TvHandoff?
    get() = handoffFrom(connectState)

private fun AppUiState.handoffFrom(state: FfiConnectState?): TvHandoff? {
    if (!config.isConfigured || config.offlineOnly || config.deviceId.isBlank()) return null
    if (playback.tvPlaybackActive || state?.connected != true) return null
    val id = state.activeDeviceId?.takeIf { it.isNotBlank() && it != config.deviceId } ?: return null
    val device = state.devices.firstOrNull { it.deviceId == id } ?: return null
    val snapshot = state.snapshots[id] ?: device.snapshot ?: return null
    if (!snapshot.isPlaying || !snapshot.hasTransferableContent()) return null
    return TvHandoff(id, device.name, snapshot, device.platform)
}

internal enum class TvConnectAction { CONTROL, LOAD_QUEUE, TRANSFER, FAILED }

internal data class TvConnectEvent(val message: String, val action: TvConnectAction, val started: Boolean = false) {
    val transfer get() = action == TvConnectAction.TRANSFER
    val failed get() = action == TvConnectAction.FAILED
    val loadedQueue get() = transfer || action == TvConnectAction.LOAD_QUEUE

    // Nothing from the phone should interrupt someone choosing a playlist on the TV.
    fun opensPlayer(browsing: Boolean, transferring: Boolean) =
        (transfer && transferring) || (started && !browsing)
}

internal class TvConnect(private val context: Context) {
    private class Claim(val deviceId: String, val received: CompletableDeferred<Unit> = CompletableDeferred())
    private val pending = AtomicReference<Claim?>()
    private val feedback = MutableSharedFlow<TvConnectEvent>(
        extraBufferCapacity = 8,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    val events = feedback.asSharedFlow()

    fun remoteAction(
        sender: String,
        state: FfiConnectState?,
        action: TvConnectAction = TvConnectAction.CONTROL,
        started: Boolean = false,
    ) {
        val transfer = action == TvConnectAction.TRANSFER
        if (transfer) pending.get()?.takeIf { it.deviceId == sender }?.received?.complete(Unit)
        val name = state?.devices?.firstOrNull { it.deviceId == sender }?.name.orEmpty()
            .ifBlank { "Soulbeet Connect" }
        val text = if (transfer) R.string.android_tv_transferred_from else R.string.android_tv_controlled_from
        val message = LocalizedContext.wrapSaved(context).getString(text, name)
        feedback.tryEmit(TvConnectEvent(message, action, started))
    }

    fun cancelClaim() {
        pending.getAndSet(null)?.received?.cancel()
    }

    /** Somebody has asked on this TV for the music of another device. */
    val isClaiming: Boolean get() = pending.get() != null

    suspend fun claim(handoff: TvHandoff, core: CoreClient?, current: () -> AppUiState) {
        val request = Claim(handoff.deviceId)
        if (!pending.compareAndSet(null, request)) return
        try {
            val accepted = withTimeoutOrNull(15_000L) {
                if (core == null || core.isOfflineOnly()) return@withTimeoutOrNull false
                val live = core.connectState()
                request.received.ensureActive()
                val state = current()
                if (!handoff.matches(state.tvHandoff) || !handoff.matches(state.handoffFrom(live))) {
                    return@withTimeoutOrNull false
                }
                // The socket send only queues a request. Wait for the player to accept the queue.
                core.connectClaimActive()
                request.received.await()
                true
            }
            if (accepted == true) return
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            // A disconnected socket and a stale source need the same retry.
        } finally {
            pending.compareAndSet(request, null)
        }
        val message = LocalizedContext.wrapSaved(context).getString(R.string.android_tv_transfer_failed)
        feedback.emit(TvConnectEvent(message, TvConnectAction.FAILED))
    }
}
