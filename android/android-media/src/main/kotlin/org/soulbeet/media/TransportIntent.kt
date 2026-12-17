package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.SessionError
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay

/** Owned by the player thread. A pause, stop, focus loss or new selection supersedes pending work. */
@OptIn(UnstableApi::class)
internal class TransportIntent {
    // Only the player thread advances this value. The outbox checks it just before writing.
    @Volatile
    var generation: Long = 0
        private set

    fun advance(): Long = ++generation

    fun isCurrent(request: Long): Boolean = request == generation

    fun canResume(request: Long, player: Player): Boolean =
        isCurrent(request) && player.playWhenReady &&
            player.playbackSuppressionReason == Player.PLAYBACK_SUPPRESSION_REASON_NONE

    suspend fun retry(request: Long, player: Player, backoffMs: Long, activePlayer: () -> Player?) {
        val mediaId = player.currentMediaItem?.mediaId ?: return
        delay(backoffMs)
        if (activePlayer() !== player || !canResume(request, player)) return
        if (player.currentMediaItem?.mediaId != mediaId) return
        // prepare() retains playWhenReady. Never issue play() from a delayed retry.
        player.prepare()
    }

    fun canCommitRadio(request: Long, player: Player, seedTrackId: String): Boolean {
        if (!isCurrent(request) || player.currentMediaItemIndex !in 0 until player.mediaItemCount) return false
        val seed = player.currentMediaItem ?: return false
        return AutoBrowseTree.resolveTrackId(seed) == seedTrackId
    }

    /**
     * A successful empty result instructs Media3 to clear the queue. Only a deliberate clear may
     * return one. Rejections need a controller state refresh even when they were silently
     * superseded by a newer request (null error).
     */
    suspend fun resolveSelection(
        request: Long,
        clear: Boolean,
        onRejected: (SessionError?) -> Unit,
        resolve: suspend () -> HydratedQueueResult?,
    ): HydratedQueueResult {
        fun requireCurrent() {
            if (!isCurrent(request)) {
                onRejected(null)
                throw UnsupportedOperationException("Selection superseded")
            }
        }
        requireCurrent()
        if (clear) return HydratedQueueResult(emptyList(), C.INDEX_UNSET, C.TIME_UNSET)
        val result = try {
            resolve()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            requireCurrent()
            val error = SessionError(SessionError.ERROR_IO, "I couldn’t reach your library. Try again in a moment.")
            onRejected(error)
            throw UnsupportedOperationException(error.message, e)
        }
        requireCurrent()
        if (result != null && result.items.isNotEmpty()) return result
        val error = if (result == null) {
            AutoLibraryState.unavailable()
        } else {
            SessionError(SessionError.ERROR_BAD_VALUE, "I couldn’t find that song.")
        }
        onRejected(error)
        throw UnsupportedOperationException(error.message)
    }
}
