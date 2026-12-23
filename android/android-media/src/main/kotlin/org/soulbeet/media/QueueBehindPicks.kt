package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi

/**
 * New picks are listened to in front of the queue. The queue from before waits here and comes back
 * paused when no pick is left to play. The rule is in docs/discovery.md.
 */
@OptIn(UnstableApi::class)
internal class QueueBehindPicks(private val onWaiting: (Boolean) -> Unit) {
    /** Without songs when nothing was there. [order] is empty without shuffle. */
    class Kept(
        val items: List<MediaItem>,
        val index: Int = 0,
        val positionMs: Long = 0L,
        val order: List<Int> = emptyList(),
    )

    /** Null unless New picks play. */
    var kept: Kept? = null
        private set(value) {
            val waited = isWaiting
            field = value
            isOver = false
            if (waited != isWaiting) onWaiting(isWaiting)
        }

    val isWaiting: Boolean
        get() = kept?.items?.isNotEmpty() == true

    /** No pick is left to play. The queue may still have to wait for something else. */
    var isOver = false

    /**
     * New picks are about to replace the queue. A second pick has the same queue behind it, then
     * this is false.
     */
    fun hold(player: Player, positionMs: Long): Boolean {
        if (kept != null) {
            isOver = false
            return false
        }
        kept = Kept(
            items = (0 until player.mediaItemCount).map(player::getMediaItemAt),
            index = player.currentMediaItemIndex,
            positionMs = positionMs.coerceAtLeast(0L),
            order = if (player.shuffleModeEnabled) {
                ShuffleOrderHelper.extractShuffleOrder(player).toList()
            } else {
                emptyList()
            },
        )
        return true
    }

    /** Something newer was started. */
    fun forget() {
        kept = null
    }

    fun putBack(before: Kept) {
        kept = before
    }

    /**
     * The queue as it comes back, without the songs that are [gone]. If the one it stood on is
     * gone, the next one in the order of play starts from its beginning.
     */
    fun take(gone: Set<String>): Kept? {
        val before = kept ?: return null
        kept = null
        val stays = before.items.map { AutoBrowseTree.resolveTrackId(it) !in gone }
        val staying = stays.indices.filter { stays[it] }
        if (staying.isEmpty()) return null
        val order = before.order.ifEmpty { stays.indices.toList() }
        val turn = order.indexOf(before.index)
        val index = (order.drop(turn) + order.take(turn).asReversed()).first { stays[it] }
        return Kept(
            items = staying.map(before.items::get),
            index = staying.indexOf(index),
            positionMs = if (index == before.index) before.positionMs else 0L,
            order = before.order.filter { stays[it] }.map(staying::indexOf),
        )
    }

    companion object {
        /** Whether leaving the picks loses nothing that was put into the queue since. */
        fun playsOnlyPicks(player: Player): Boolean = player.mediaItemCount > 0 &&
            (0 until player.mediaItemCount).all { AutoBrowseTree.isNewPick(player.getMediaItemAt(it)) }

        /** Whether nothing follows the current song once the ones at [leaving] are out of the queue. */
        fun isLast(player: Player, leaving: Collection<Int> = emptySet()): Boolean {
            val timeline = player.currentTimeline
            val mode = when (player.repeatMode) {
                Player.REPEAT_MODE_ALL -> Player.REPEAT_MODE_ALL
                else -> Player.REPEAT_MODE_OFF
            }
            var index = player.currentMediaItemIndex
            repeat(player.mediaItemCount) {
                index = timeline.getNextWindowIndex(index, mode, player.shuffleModeEnabled)
                if (index == C.INDEX_UNSET) return true
                if (index !in leaving) return false
            }
            return true
        }
    }
}
