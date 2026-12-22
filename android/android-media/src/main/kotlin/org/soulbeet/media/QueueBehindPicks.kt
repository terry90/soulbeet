package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi

/**
 * New picks are listened to in front of the queue. The queue from before waits here and comes back
 * paused, where it was, when the picks are over.
 */
@OptIn(UnstableApi::class)
internal class QueueBehindPicks {
    class Kept(val items: List<MediaItem>, val index: Int, val positionMs: Long, val order: List<Int>)

    private var kept: Kept? = null

    /** New picks are about to replace the queue. A second pick has the same queue behind it. */
    fun hold(player: Player, positionMs: Long) {
        if (isWaiting(player) || playsOnlyPicks(player)) return
        kept = Kept(
            items = (0 until player.mediaItemCount).map(player::getMediaItemAt),
            index = player.currentMediaItemIndex,
            positionMs = positionMs.coerceAtLeast(0L),
            order = ShuffleOrderHelper.extractShuffleOrder(player).toList(),
        ).takeIf { it.items.isNotEmpty() }
    }

    /** [cut]: songs were taken out. Else an empty queue is one that the listener cleared. */
    fun queueChanged(player: Player, cut: Boolean) {
        if (if (player.mediaItemCount == 0) !cut else picks(player) == 0) kept = null
    }

    fun isWaiting(player: Player): Boolean =
        kept != null && (player.mediaItemCount == 0 || picks(player) > 0)

    /** Whether leaving the picks loses nothing that was put into the queue since. */
    fun playsOnlyPicks(player: Player): Boolean =
        player.mediaItemCount > 0 && picks(player) == player.mediaItemCount

    fun hasEnded(player: Player): Boolean =
        isWaiting(player) && (player.mediaItemCount == 0 || player.playbackState == Player.STATE_ENDED)

    /** The song was dropped or deleted, so it does not come back with the queue either. */
    fun forget(trackId: String) {
        val before = kept ?: return
        fun stays(index: Int) = AutoBrowseTree.resolveTrackId(before.items[index]) != trackId
        val staying = before.items.indices.filter(::stays)
        if (staying.size == before.items.size) return
        kept = Kept(
            items = staying.map(before.items::get),
            index = staying.count { it < before.index }.coerceAtMost((staying.size - 1).coerceAtLeast(0)),
            positionMs = if (stays(before.index)) before.positionMs else 0L,
            order = before.order.filter(::stays).map(staying::indexOf),
        ).takeIf { staying.isNotEmpty() }
    }

    fun take(): Kept? = kept.also { kept = null }

    private fun picks(player: Player): Int = (0 until player.mediaItemCount).count {
        player.getMediaItemAt(it).mediaMetadata.extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL) == AutoBrowseTree.NEW_PICKS_LABEL
    }
}
