package org.soulbeet.app

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import org.soulbeet.app.data.QueueCuts
import java.util.concurrent.CopyOnWriteArrayList

/** Notes what is asked of the player's queue, from any thread. Like the player it takes only what is there. */
internal class FakeQueueCuts(private val onCut: () -> Unit = {}) : QueueCuts {
    var queue = emptyList<String>()
    override val openCuts = MutableStateFlow(emptySet<String>())
    val entries = CopyOnWriteArrayList<Pair<Int, String>>()
    val copies = CopyOnWriteArrayList<String>()
    var clearedUpNext = 0
    val restored = CopyOnWriteArrayList<String>()
    val forgotten = CopyOnWriteArrayList<String>()

    private fun open(key: String) {
        onCut()
        openCuts.update { it + key }
    }

    override fun cutEntry(key: String, index: Int, trackId: String, onTaken: () -> Unit) {
        if (queue.getOrNull(index) != trackId) return
        queue = queue.filterIndexed { at, _ -> at != index }
        entries += index to trackId
        open(key)
        onTaken()
    }

    override fun cutCopies(key: String, trackId: String) {
        copies += trackId
        open(key)
    }

    override fun cutUpNext(key: String, onTaken: () -> Unit) {
        clearedUpNext++
        open(key)
        onTaken()
    }

    override fun restore(key: String) {
        restored += key
        openCuts.update { it - key }
    }

    override fun forget(key: String) {
        forgotten += key
        openCuts.update { it - key }
    }
}
