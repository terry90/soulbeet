package org.soulbeet.app.data

import kotlinx.coroutines.flow.StateFlow

/** Takes songs out of this phone's queue under a key, so that they can return to their places. */
interface QueueCuts {
    /** Keys of what can still return. The player forgets them when another queue takes over. */
    val openCuts: StateFlow<Set<String>>

    fun cutEntry(key: String, index: Int, trackId: String)

    fun cutCopies(key: String, trackId: String)

    fun cutUpNext(key: String)

    fun restore(key: String)

    fun forget(key: String)
}
