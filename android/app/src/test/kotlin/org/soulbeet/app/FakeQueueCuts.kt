package org.soulbeet.app

import kotlinx.coroutines.flow.MutableStateFlow
import org.soulbeet.app.data.QueueCuts

/** Notes what is asked of the player's queue. */
internal class FakeQueueCuts(private val onCut: () -> Unit = {}) : QueueCuts {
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

    override fun cutEntry(key: String, index: Int, trackId: String) {
        entries += index to trackId
        open(key)
    }

    override fun cutCopies(key: String, trackId: String) {
        copies += trackId
        open(key)
    }

    override fun cutUpNext(key: String) {
        clearedUpNext++
        open(key)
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
