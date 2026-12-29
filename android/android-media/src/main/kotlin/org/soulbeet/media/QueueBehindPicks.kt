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
internal class QueueBehindPicks(
    private val endlessEdition: () -> Long = { 0L },
    private val onWaiting: (Boolean) -> Unit,
) {
    /** [order] is empty without shuffle. */
    class Kept(
        val items: List<MediaItem>,
        val index: Int,
        val positionMs: Long,
        val order: List<Int>,
        val endlessEdition: Long,
    ) {
        /** With the songs that were put between the picks, unless they stand here already. */
        fun followedBy(added: List<MediaItem>): Kept {
            val here = items.mapTo(HashSet(), AutoBrowseTree::resolveTrackId)
            val all = items + added.filter { here.add(AutoBrowseTree.resolveTrackId(it)) }
            val turns = if (order.isEmpty()) order else order + (items.size until all.size)
            return Kept(all, index, positionMs, turns, endlessEdition)
        }
    }

    /** Null when nothing waits. */
    var kept: Kept? = null
        private set(value) {
            val waited = isWaiting
            field = value
            isOver = false
            if (waited != isWaiting) onWaiting(isWaiting)
        }

    val isWaiting: Boolean
        get() = kept != null

    /** No pick is left to play. The queue may still have to wait for something else. */
    var isOver = false

    /**
     * New picks are about to replace the queue. True when it waits behind them from now on. A
     * second pick has the same queue behind it, or none if nothing but picks plays.
     */
    fun hold(player: Player, positionMs: Long): Boolean {
        val queue = player.queue()
        kept?.let { waiting ->
            kept = waiting.followedBy(queue.filterNot(AutoBrowseTree::isNewPick))
            return false
        }
        if (queue.isEmpty() || playsOnlyPicks(player)) return false
        kept = Kept(
            items = queue,
            index = player.currentMediaItemIndex,
            positionMs = positionMs.coerceAtLeast(0L),
            endlessEdition = endlessEdition(),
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
        val order = before.order.ifEmpty { before.items.indices.toList() }
        val turn = order.indexOf(before.index)
        val discardSuggestions = before.endlessEdition != endlessEdition()
        val stays = BooleanArray(before.items.size)
        order.forEachIndexed { at, raw ->
            val item = before.items[raw]
            stays[raw] = AutoBrowseTree.resolveTrackId(item) !in gone &&
                !(discardSuggestions && at > turn && AutoBrowseTree.isEndlessFromExtras(item.mediaMetadata.extras))
        }
        val staying = stays.indices.filter { stays[it] }
        if (staying.isEmpty()) return null
        val index = (order.drop(turn) + order.take(turn).asReversed()).first { stays[it] }
        return Kept(
            items = staying.map(before.items::get),
            index = staying.indexOf(index),
            positionMs = if (index == before.index) before.positionMs else 0L,
            order = before.order.filter { stays[it] }.map(staying::indexOf),
            endlessEdition = endlessEdition(),
        )
    }

    companion object {
        private fun Player.queue(): List<MediaItem> = (0 until mediaItemCount).map(::getMediaItemAt)

        /**
         * Whether leaving the picks loses nothing that was put into the queue since. What Endless
         * put behind them is not a choice of the listener.
         */
        fun playsOnlyPicks(player: Player): Boolean =
            player.currentMediaItem?.let(AutoBrowseTree::isNewPick) == true && player.queue().all {
                AutoBrowseTree.isNewPick(it) || AutoBrowseTree.isEndlessFromExtras(it.mediaMetadata.extras)
            }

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
