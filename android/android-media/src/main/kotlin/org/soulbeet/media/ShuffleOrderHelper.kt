package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import kotlin.random.Random

/**
 * Pure, unit-testable helpers for managing ExoPlayer's active shuffle order while maintaining
 * Soulbeet's queue invariants:
 * - Currently playing track pinned at shuffle position `0` on fresh shuffles.
 * - Endless recommendations always remain at the tail after manual tracks.
 * - Play Next, Add to Queue, Endless Append, Move, Promote, and Radio Replace preserve shuffle
 *   order without breaking linear indices when shuffle is toggled back off.
 */
@OptIn(UnstableApi::class)
internal object ShuffleOrderHelper {
    /** Walk forward once, never retrying the failed occurrence even with repeat enabled. */
    fun nextCachedIndex(player: Player, cachedIds: Set<String>): Int? {
        val timeline = player.currentTimeline
        val count = player.mediaItemCount
        var index = player.currentMediaItemIndex
        if (cachedIds.isEmpty() || index !in 0 until count || timeline.windowCount != count) return null
        val visited = hashSetOf(index)
        while (visited.size < count) {
            index = timeline.getNextWindowIndex(index, Player.REPEAT_MODE_OFF, player.shuffleModeEnabled)
            if (index !in 0 until count || !visited.add(index)) return null
            if (AutoBrowseTree.resolveTrackId(player.getMediaItemAt(index)) in cachedIds) return index
        }
        return null
    }


    /**
     * Walks [player]'s active timeline in shuffle order from first window to last window,
     * returning an array of raw linear indices in playback order.
     */
    fun extractShuffleOrder(player: Player): IntArray {
        val count = player.mediaItemCount
        if (count <= 0) return IntArray(0)
        val timeline = player.currentTimeline
        if (timeline.isEmpty) return IntArray(count) { it }

        val result = ArrayList<Int>(count)
        val visited = HashSet<Int>(count)
        var cursor = timeline.getFirstWindowIndex(/* shuffleModeEnabled = */ true)
        while (cursor != C.INDEX_UNSET && result.size < count) {
            if (cursor !in 0 until count || !visited.add(cursor)) break
            result.add(cursor)
            cursor = timeline.getNextWindowIndex(
                cursor,
                Player.REPEAT_MODE_OFF,
                /* shuffleModeEnabled = */ true,
            )
        }
        if (result.size < count) {
            for (i in 0 until count) {
                if (visited.add(i)) {
                    result.add(i)
                }
            }
        }
        return result.toIntArray()
    }

    /**
     * Builds a fresh shuffle permutation of `0 until count`:
     * - Pins [currentIndex] at position `0` (when valid).
     * - Randomly shuffles remaining non-Endless indices. If at least 2 manual others exist and
     *   [previousOrder] is provided, guarantees the returned order differs from [previousOrder].
     * - Appends remaining [endlessIndices] at the tail in their existing order so Endless tracks
     *   always play after manual tracks.
     */
    fun buildFreshShuffleOrder(
        count: Int,
        currentIndex: Int,
        endlessIndices: Set<Int>,
        random: Random = Random.Default,
        previousOrder: IntArray? = null,
    ): IntArray {
        if (count <= 0) return IntArray(0)
        val validCurrent = currentIndex.takeIf { it in 0 until count }
        val manualOthers = ArrayList<Int>(count)
        val endlessTail = ArrayList<Int>()
        for (i in 0 until count) {
            if (i == validCurrent) continue
            if (i in endlessIndices) {
                endlessTail.add(i)
            } else {
                manualOthers.add(i)
            }
        }

        fun assemble(): IntArray {
            val out = IntArray(count)
            var pos = 0
            if (validCurrent != null) {
                out[pos++] = validCurrent
            }
            for (m in manualOthers) {
                out[pos++] = m
            }
            for (e in endlessTail) {
                out[pos++] = e
            }
            return out
        }

        if (manualOthers.size >= 2) {
            manualOthers.shuffle(random)
            var candidate = assemble()
            if (previousOrder != null && candidate.contentEquals(previousOrder)) {
                var attempts = 0
                while (attempts < 4 && candidate.contentEquals(previousOrder)) {
                    manualOthers.shuffle(random)
                    candidate = assemble()
                    attempts++
                }
                if (candidate.contentEquals(previousOrder)) {
                    val tmp = manualOthers[0]
                    manualOthers[0] = manualOthers[1]
                    manualOthers[1] = tmp
                    candidate = assemble()
                }
            }
            return candidate
        }

        return assemble()
    }

    /**
     * Updates [oldOrder] after inserting [insertCount] items at [insertRawIndex] (Play Next):
     * - Shifts every existing raw index `>= insertRawIndex` by `+insertCount`.
     * - Splices `insertRawIndex until (insertRawIndex + insertCount)` immediately after
     *   [currentRawIndex]'s position in the shifted order.
     */
    fun insertAfterCurrent(
        oldOrder: IntArray,
        insertRawIndex: Int,
        insertCount: Int,
        currentRawIndex: Int,
    ): IntArray {
        if (insertCount <= 0) return oldOrder.copyOf()
        val shifted = ArrayList<Int>(oldOrder.size + insertCount)
        for (raw in oldOrder) {
            shifted.add(if (raw >= insertRawIndex) raw + insertCount else raw)
        }
        val shiftedCurrent = if (currentRawIndex >= insertRawIndex) {
            currentRawIndex + insertCount
        } else {
            currentRawIndex
        }
        val curPos = shifted.indexOf(shiftedCurrent)
        val insertPos = if (curPos >= 0) curPos + 1 else 0
        val inserted = List(insertCount) { insertRawIndex + it }
        shifted.addAll(insertPos, inserted)
        return shifted.toIntArray()
    }

    /**
     * Updates [oldOrder] after inserting [insertCount] manual items at [insertRawIndex]
     * (Add to Queue):
     * - Shifts every existing raw index `>= insertRawIndex` by `+insertCount`.
     * - Splices `insertRawIndex until (insertRawIndex + insertCount)` immediately before the first
     *   upcoming Endless item after [currentRawIndex] in shuffle order (or at the tail if none).
     */
    fun insertBeforeEndless(
        oldOrder: IntArray,
        insertRawIndex: Int,
        insertCount: Int,
        currentRawIndex: Int,
        isEndlessAtNewRaw: (Int) -> Boolean,
    ): IntArray {
        if (insertCount <= 0) return oldOrder.copyOf()
        val shifted = ArrayList<Int>(oldOrder.size + insertCount)
        for (raw in oldOrder) {
            shifted.add(if (raw >= insertRawIndex) raw + insertCount else raw)
        }
        val shiftedCurrent = if (currentRawIndex >= insertRawIndex) {
            currentRawIndex + insertCount
        } else {
            currentRawIndex
        }
        val curPos = shifted.indexOf(shiftedCurrent)
        val searchStart = if (curPos >= 0) curPos + 1 else 0
        val firstEndlessPos = (searchStart until shifted.size).firstOrNull { pos ->
            isEndlessAtNewRaw(shifted[pos])
        }
        val insertPos = firstEndlessPos ?: shifted.size
        val inserted = List(insertCount) { insertRawIndex + it }
        shifted.addAll(insertPos, inserted)
        return shifted.toIntArray()
    }

    /**
     * Updates [oldOrder] after appending [insertCount] Endless items at [insertRawIndex]:
     * - Shifts any existing raw index `>= insertRawIndex` by `+insertCount`.
     * - Appends `insertRawIndex until (insertRawIndex + insertCount)` at the tail.
     */
    fun appendAtTail(
        oldOrder: IntArray,
        insertRawIndex: Int,
        insertCount: Int,
    ): IntArray {
        if (insertCount <= 0) return oldOrder.copyOf()
        val out = IntArray(oldOrder.size + insertCount)
        for (i in oldOrder.indices) {
            val raw = oldOrder[i]
            out[i] = if (raw >= insertRawIndex) raw + insertCount else raw
        }
        for (k in 0 until insertCount) {
            out[oldOrder.size + k] = insertRawIndex + k
        }
        return out
    }

    /**
     * Moves the entry at [fromShufflePos] to [toShufflePos] within [oldOrder] without modifying
     * underlying raw linear indices.
     */
    fun moveInShuffleOrder(
        oldOrder: IntArray,
        fromShufflePos: Int,
        toShufflePos: Int,
    ): IntArray {
        if (fromShufflePos !in oldOrder.indices ||
            toShufflePos !in oldOrder.indices ||
            fromShufflePos == toShufflePos
        ) {
            return oldOrder.copyOf()
        }
        val list = oldOrder.toMutableList()
        val moved = list.removeAt(fromShufflePos)
        list.add(toShufflePos, moved)
        return list.toIntArray()
    }

    /**
     * Moves a promoted Endless track at [rawIndex] immediately before the first upcoming Endless
     * track after [currentRawIndex] in [oldOrder] (if it currently sits behind one).
     */
    fun promoteEndlessInShuffleOrder(
        oldOrder: IntArray,
        rawIndex: Int,
        currentRawIndex: Int,
        isEndlessAtRaw: (Int) -> Boolean,
    ): IntArray {
        val rawPos = oldOrder.indexOf(rawIndex)
        if (rawPos < 0) return oldOrder.copyOf()
        val curPos = oldOrder.indexOf(currentRawIndex)
        if (curPos < 0 || rawPos <= curPos) return oldOrder.copyOf()
        val firstEndlessPos = ((curPos + 1) until rawPos).firstOrNull { pos ->
            isEndlessAtRaw(oldOrder[pos])
        } ?: return oldOrder.copyOf()
        return moveInShuffleOrder(oldOrder, rawPos, firstEndlessPos)
    }

    /**
     * Returns all raw indices appearing strictly after [currentRawIndex] in [oldOrder], sorted in
     * descending order for safe in-place removal from ExoPlayer without shifting earlier targets.
     */
    fun collectUpcomingIndicesDescending(
        oldOrder: IntArray,
        currentRawIndex: Int,
    ): List<Int> {
        val curPos = oldOrder.indexOf(currentRawIndex)
        if (curPos < 0 || curPos >= oldOrder.lastIndex) return emptyList()
        val upcoming = ArrayList<Int>(oldOrder.size - curPos - 1)
        for (pos in (curPos + 1) until oldOrder.size) {
            upcoming.add(oldOrder[pos])
        }
        upcoming.sortDescending()
        return upcoming
    }

    /**
     * Computes the post-replacement shuffle order after removing all items appearing after
     * [currentRawIndex] in [oldOrder] and inserting [newItemsCount] items at [newItemsRawStart].
     *
     * Preserves played history and the currently playing track in their exact shuffle positions
     * (remapping their raw indices after upcoming removals) and places the new items next in order.
     */
    fun replaceUpcomingInShuffleOrder(
        oldOrder: IntArray,
        currentRawIndex: Int,
        newItemsRawStart: Int,
        newItemsCount: Int,
    ): IntArray {
        val curPos = oldOrder.indexOf(currentRawIndex)
        if (curPos < 0) {
            return IntArray(newItemsCount.coerceAtLeast(0)) { newItemsRawStart + it }
        }
        val removed = HashSet<Int>((oldOrder.size - curPos - 1).coerceAtLeast(0))
        for (pos in (curPos + 1) until oldOrder.size) {
            removed.add(oldOrder[pos])
        }
        val countNew = newItemsCount.coerceAtLeast(0)
        val out = IntArray(curPos + 1 + countNew)
        for (pos in 0..curPos) {
            val oldRaw = oldOrder[pos]
            var shifted = oldRaw - removed.count { it < oldRaw }
            if (shifted >= newItemsRawStart) {
                shifted += countNew
            }
            out[pos] = shifted
        }
        for (k in 0 until countNew) {
            out[curPos + 1 + k] = newItemsRawStart + k
        }
        return out
    }
}
