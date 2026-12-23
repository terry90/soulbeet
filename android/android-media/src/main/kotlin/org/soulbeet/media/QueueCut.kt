package org.soulbeet.media

import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.Player
import androidx.media3.common.Timeline
import androidx.media3.common.util.UnstableApi

/** What to take out of the queue. */
internal sealed interface QueuePick {
    /** One entry. [trackId] guards against a queue that changed on the way here. */
    data class Entry(val index: Int, val trackId: String) : QueuePick

    data class Copies(val trackId: String) : QueuePick

    data object UpNext : QueuePick

    companion object {
        fun from(args: Bundle): QueuePick {
            val trackId = args.getString(AutoBrowseTree.EXTRA_TRACK_ID).orEmpty()
            return when {
                args.getBoolean(AutoCustomActions.EXTRA_CUT_UP_NEXT) -> UpNext
                args.containsKey(AutoCustomActions.EXTRA_INDEX) ->
                    Entry(args.getInt(AutoCustomActions.EXTRA_INDEX), trackId)
                else -> Copies(trackId)
            }
        }
    }
}

/**
 * Songs that left the queue, and where each of them stood. The queue may change before they come
 * back, so a place is kept as the entries around it and not as an index.
 */
internal class QueueCut(
    val songs: List<Song>,
    /** The entries that stayed, in queue order and in playback order. */
    val linear: List<Any>,
    val playback: List<Any>,
) {
    class Song(
        val item: MediaItem,
        /** How many of the entries that stayed stood before it. */
        val linearRank: Int,
        val playbackRank: Int,
        /** Its own turn, for neighbours that left together. */
        val turn: Int,
        val wasCurrent: Boolean,
    ) {
        val isEndless: Boolean
            get() = AutoBrowseTree.isEndlessFromExtras(item.mediaMetadata.extras)
    }
}

@OptIn(UnstableApi::class)
internal object QueueCutter {
    fun indicesOf(player: Player, pick: QueuePick): List<Int> = when (pick) {
        is QueuePick.Entry -> listOf(pick.index).filter {
            it in 0 until player.mediaItemCount &&
                AutoBrowseTree.resolveTrackId(player.getMediaItemAt(it)) == pick.trackId
        }
        is QueuePick.Copies -> (0 until player.mediaItemCount).filter {
            pick.trackId.isNotBlank() &&
                AutoBrowseTree.resolveTrackId(player.getMediaItemAt(it)) == pick.trackId
        }
        QueuePick.UpNext -> {
            val order = playbackOrder(player)
            order.drop(order.indexOf(player.currentMediaItemIndex) + 1).sorted()
        }
    }

    /**
     * Takes the entries at [indices] out. If the current one is among them, the next one that
     * stays plays on, or playback pauses when there is none.
     */
    fun cut(player: Player, indices: List<Int>): QueueCut? {
        val gone = indices.filter { it in 0 until player.mediaItemCount }.toSortedSet()
        if (gone.isEmpty()) return null
        val uids = uids(player)
        val order = playbackOrder(player)
        val current = player.currentMediaItemIndex
        val turns = HashMap<Int, Pair<Int, Int>>()
        order.forEachIndexed { turn, index ->
            if (index in gone) turns[index] = turn to (turn - turns.size)
        }
        val cut = QueueCut(
            songs = gone.mapIndexed { earlier, index ->
                val (turn, rank) = turns.getValue(index)
                QueueCut.Song(player.getMediaItemAt(index), index - earlier, rank, turn, index == current)
            },
            linear = uids.filterIndexed { index, _ -> index !in gone },
            playback = order.filter { it !in gone }.map { uids[it] },
        )
        var from = 0
        val others = gone.filter { it != current }
        // Neighbours leave in one step, from the end so that the indices before them stay.
        val runs = mutableListOf<IntRange>()
        while (from < others.size) {
            var to = from
            while (to + 1 < others.size && others[to + 1] == others[to] + 1) to++
            runs += others[from]..others[to]
            from = to + 1
        }
        for (run in runs.asReversed()) player.removeMediaItems(run.first, run.last + 1)
        if (current in gone) removeCurrent(player)
        return cut
    }

    private fun removeCurrent(player: Player) {
        val current = player.currentMediaItemIndex
        val next = player.nextMediaItemIndex
        if (next == C.INDEX_UNSET || next == current) {
            player.pause()
            player.removeMediaItem(current)
            return
        }
        val resume = player.playWhenReady
        player.seekTo(next, C.TIME_UNSET)
        player.removeMediaItem(current)
        if (resume) {
            if (player.playbackState == Player.STATE_IDLE) player.prepare()
            player.play()
        }
    }

    /**
     * Puts the songs back without touching the one that plays. When nothing plays any more, the
     * song that was current is ready again, paused. When the queue ran out in the meantime, the next
     * song plays. False if no song could come back.
     */
    fun restore(
        player: Player,
        cut: QueueCut,
        keepEndless: Boolean,
        sameShuffle: Boolean,
        applyShuffleOrder: (IntArray) -> Unit,
    ): Boolean {
        val songs = cut.songs.filter { keepEndless || !it.isEndless }
        if (songs.isEmpty()) return false
        val before = uids(player)
        val order = playbackOrder(player)
        val current = if (before.isEmpty()) C.INDEX_UNSET else player.currentMediaItemIndex
        val ranOut = player.playWhenReady && player.playbackState == Player.STATE_ENDED
        val idle = before.isEmpty() ||
            (!player.playWhenReady && player.playbackState == Player.STATE_ENDED)
        fun isEndless(index: Int) =
            AutoBrowseTree.isEndlessFromExtras(player.getMediaItemAt(index).mediaMetadata.extras)

        val places = places(cut.linear, before, songs.map { it.linearRank }, current, ::isEndless)
        val turns: List<Pair<Int, Int>> = if (sameShuffle) {
            val byTurn = songs.indices.sortedBy { songs[it].turn }
            places(
                cut.playback,
                order.map { before[it] },
                byTurn.map { songs[it].playbackRank },
                order.indexOf(current),
            ) { isEndless(order[it]) }.zip(byTurn)
        } else {
            val upcoming = order.indexOf(current) + 1
            val firstEndless = (upcoming until order.size).firstOrNull { isEndless(order[it]) } ?: order.size
            songs.indices.map { (if (songs[it].isEndless) order.size else firstEndless) to it }.sortedBy { it.first }
        }

        val newIndex = IntArray(songs.size)
        val moved = IntArray(before.size)
        var next = 0
        for (index in 0..before.size) {
            while (next < songs.size && places[next] <= index) newIndex[next] = index + next++
            if (index < before.size) moved[index] = index + next
        }
        var from = 0
        while (from < songs.size) {
            var to = from
            while (to + 1 < songs.size && newIndex[to + 1] == newIndex[to] + 1) to++
            player.addMediaItems(newIndex[from], songs.subList(from, to + 1).map { it.item })
            from = to + 1
        }

        if (player.shuffleModeEnabled) {
            val shuffled = ArrayList<Int>(player.mediaItemCount)
            var at = 0
            for (turn in 0..order.size) {
                while (at < turns.size && turns[at].first <= turn) shuffled += newIndex[turns[at++].second]
                if (turn < order.size) shuffled += moved[order[turn]]
            }
            applyShuffleOrder(shuffled.toIntArray())
        }
        val played = songs.indexOfFirst { it.wasCurrent }
        if (idle && played >= 0) {
            player.seekTo(newIndex[played], 0L)
        } else if (ranOut && player.hasNextMediaItem()) {
            player.seekTo(player.nextMediaItemIndex, 0L)
        }
        return true
    }

    /**
     * The index in [now] in front of which each of the [ranks] in [old] belongs. A song that was
     * next in line lets through what was asked to play next in the meantime.
     */
    internal fun places(
        old: List<Any>,
        now: List<Any>,
        ranks: List<Int>,
        cursor: Int,
        isEndless: (Int) -> Boolean,
    ): List<Int> {
        val found = align(old, now)
        return ranks.map { rank ->
            val before = (rank - 1 downTo 0).firstOrNull { found[it] >= 0 }?.let { found[it] }
            val after = (rank until found.size).firstOrNull { found[it] >= 0 }?.let { found[it] }
            if (before == null) return@map after ?: 0
            var place = before + 1
            if (before == cursor) {
                val end = after ?: now.size
                while (place < end && !isEndless(place)) place++
            }
            place
        }
    }

    /** Where each of [old] stands in [now], leaving out the ones that were moved past others. */
    private fun align(old: List<Any>, now: List<Any>): IntArray {
        val at = HashMap<Any, Int>(now.size * 2)
        now.forEachIndexed { index, uid -> at[uid] = index }
        val value = IntArray(old.size) { at[old[it]] ?: -1 }
        val ends = ArrayList<Int>()
        val previous = IntArray(old.size) { -1 }
        for (index in old.indices) {
            if (value[index] < 0) continue
            val length = ends.binarySearch { value[it].compareTo(value[index]) }.let { if (it < 0) -it - 1 else it }
            if (length > 0) previous[index] = ends[length - 1]
            if (length == ends.size) ends += index else ends[length] = index
        }
        val found = IntArray(old.size) { -1 }
        var index = ends.lastOrNull() ?: -1
        while (index >= 0) {
            found[index] = value[index]
            index = previous[index]
        }
        return found
    }

    private fun playbackOrder(player: Player): List<Int> =
        if (player.shuffleModeEnabled) {
            ShuffleOrderHelper.extractShuffleOrder(player).toList()
        } else {
            (0 until player.mediaItemCount).toList()
        }

    /** The player gives each entry a name of its own that survives moves and edits. */
    private fun uids(player: Player): List<Any> {
        val timeline = player.currentTimeline
        val window = Timeline.Window()
        return (0 until player.mediaItemCount).map { timeline.getWindow(it, window).uid }
    }
}
