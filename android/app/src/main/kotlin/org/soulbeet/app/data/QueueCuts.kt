package org.soulbeet.app.data

import kotlinx.coroutines.flow.StateFlow

/** Takes songs out of this phone's queue under a key, so that they can return to their places. */
interface QueueCuts {
    /** Keys of what can still return. The player forgets them when another queue takes over. */
    val openCuts: StateFlow<Set<String>>

    /** [onTaken] runs once the song is out, and never if it was not at [index] any more. */
    fun cutEntry(key: String, index: Int, trackId: String, onTaken: () -> Unit)

    fun cutCopies(key: String, trackId: String)

    /** [onTaken] runs once the queue is cleared, and never if nothing followed. */
    fun cutUpNext(key: String, onTaken: () -> Unit)

    fun restore(key: String)

    fun forget(key: String)
}
