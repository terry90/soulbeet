package org.soulbeet.app

import kotlinx.coroutines.flow.MutableStateFlow
import org.soulbeet.app.data.QueueCuts

/** Notes what is asked of the player's queue. Like the player it takes only what is there. */
internal class FakeQueueCuts(private val onCut: () -> Unit = {}) : QueueCuts {
    var queue = emptyList<String>()
    override val openCuts = MutableStateFlow(emptySet<String>())
    val entries = mutableListOf<Pair<Int, String>>()
    val copies = mutableListOf<String>()
    var clearedUpNext = 0
    val restored = mutableListOf<String>()
    val forgotten = mutableListOf<String>()

    private fun open(key: String) {
        onCut()
        openCuts.value += key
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
        openCuts.value -= key
    }

    override fun forget(key: String) {
        forgotten += key
        openCuts.value -= key
    }
}
