package org.soulbeet.media

import android.os.SystemClock
import androidx.media3.common.Player

/** What Undo can still bring back into the queue, by key. */
internal class OpenQueueCuts(private val clockMs: () -> Long = SystemClock::elapsedRealtime) {
    private class Kept(val cut: QueueCut, val shuffleDeal: Long?, val endlessEdition: Long)

    private val cuts = LinkedHashMap<String, Kept>()

    /** A cleared queue keeps Endless from filling it while it can come back, at most until then. */
    private val endlessHolds = HashMap<String, Long>()
    private var shuffleDeal = 0L
    private var endlessEdition = 0L

    val keys: Set<String> get() = cuts.keys.toSet()

    val holdsEndless: Boolean get() = endlessHolds.values.any { clockMs() < it }

    /** The queue got another shuffled order. */
    fun onShuffled() {
        shuffleDeal++
    }

    /** What Endless added so far left the queue for good. */
    fun onEndlessStripped() {
        endlessEdition++
        endlessHolds.clear()
    }

    /** Another queue took over. */
    fun clear() {
        cuts.clear()
        endlessHolds.clear()
    }

    /** False, and nothing changes, if [pick] is not in the queue any more. */
    fun cut(player: Player, key: String, pick: QueuePick): Boolean {
        val indices = QueueCutter.indicesOf(player, pick)
        if (indices.isEmpty()) return false
        // Before the queue changes, because that already asks Endless for more.
        if (pick == QueuePick.UpNext) endlessHolds[key] = clockMs() + ENDLESS_HOLD_MS
        val deal = currentDeal(player)
        cuts[key] = Kept(QueueCutter.cut(player, indices) ?: return false, deal, endlessEdition)
        return true
    }

    /** False if the songs cannot come back any more. */
    fun restore(player: Player, key: String, endlessEnabled: Boolean, applyShuffleOrder: (IntArray) -> Unit): Boolean {
        endlessHolds.remove(key)
        val kept = cuts.remove(key) ?: return false
        return QueueCutter.restore(
            player = player,
            cut = kept.cut,
            keepEndless = endlessEnabled && kept.endlessEdition == endlessEdition,
            sameShuffle = kept.shuffleDeal != null && kept.shuffleDeal == currentDeal(player),
            applyShuffleOrder = applyShuffleOrder,
        )
    }

    fun forget(key: String) {
        endlessHolds.remove(key)
        cuts.remove(key)
    }

    private fun currentDeal(player: Player): Long? = shuffleDeal.takeIf { player.shuffleModeEnabled }

    private companion object {
        /** Longer than any notice, so that a lost answer cannot stop Endless for good. */
        const val ENDLESS_HOLD_MS = 10_000L
    }
}
