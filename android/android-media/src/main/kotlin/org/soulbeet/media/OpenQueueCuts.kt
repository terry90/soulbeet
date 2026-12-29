package org.soulbeet.media

import android.os.SystemClock
import androidx.media3.common.Player

/** What Undo can still bring back into the queue, by key. */
internal class OpenQueueCuts(private val clockMs: () -> Long = SystemClock::elapsedRealtime) {
    /** [behind] is the queue behind New picks. Clearing what comes next also ends its wait. */
    private class Kept(
        val cut: QueueCut,
        val shuffleDeal: Long?,
        val endlessEdition: Long,
        val behind: QueueBehindPicks.Kept?,
    )

    private val cuts = LinkedHashMap<String, Kept>()

    /** A cleared queue keeps Endless from filling it while it can come back, at most until then. */
    private val endlessHolds = HashMap<String, Long>()
    private var shuffleDeal = 0L
    var endlessEdition = 0L
        private set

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

    /**
     * False, and nothing changes, if [pick] is not in the queue any more. Songs that are taken out
     * without a [key] do not come back.
     */
    fun cut(player: Player, key: String?, pick: QueuePick, behind: QueueBehindPicks.Kept? = null): Boolean {
        val indices = QueueCutter.indicesOf(player, pick)
        if (indices.isEmpty()) return false
        // Before the queue changes, because that already asks Endless for more.
        if (pick == QueuePick.UpNext && key != null) endlessHolds[key] = clockMs() + ENDLESS_HOLD_MS
        val deal = currentDeal(player)
        val cut = QueueCutter.cut(player, indices) ?: return false
        if (key != null) cuts[key] = Kept(cut, deal, endlessEdition, behind)
        return true
    }

    /** The queue that waited behind New picks when [key] cleared what comes next. */
    fun behind(key: String): QueueBehindPicks.Kept? = cuts[key]?.behind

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
