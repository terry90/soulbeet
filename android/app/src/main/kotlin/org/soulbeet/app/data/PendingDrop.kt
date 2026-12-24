package org.soulbeet.app.data

import org.soulbeet.app.R
import org.soulbeet.core.FfiOutboxMutation

/** What happens to the song when Undo is over. */
enum class PendingDropMode {
    /** Removes a pending Discovery song. Never touches a file of the library. */
    DropDiscovery,

    /** Deletes a song that the server has confirmed belongs to this listener alone. */
    DeleteFromLibrary,

    /** Takes a song that others need, or that nobody could check, out of the mixes. */
    UnstarAndHide,
}

data class PendingDropAction(
    val trackId: String,
    val title: String,
    val discoveryTrackId: String?,
    val mode: PendingDropMode,
    /** The dropped song leaves a seasonal mix, which the words say. */
    val isSeasonal: Boolean = false,
) {
    /** The library and Discovery ID, as far as the song has them. */
    val ids: Set<String>
        get() = setOfNotNull(trackId, discoveryTrackId).filterTo(mutableSetOf()) { it.isNotBlank() }

    /** Drops and deletions leave every list. A song that is only hidden leaves the mixes. */
    val leavesLists: Boolean get() = mode != PendingDropMode.UnstarAndHide

    val undoKey: String
        get() = "removal:${trackId.ifBlank { discoveryTrackId.orEmpty() }}"

    val message: UndoMessage
        get() = UndoMessage.Text(
            when (mode) {
                PendingDropMode.DropDiscovery ->
                    if (isSeasonal) R.string.undo_removed_from_mix else R.string.undo_dropped
                PendingDropMode.DeleteFromLibrary -> R.string.undo_deleting
                PendingDropMode.UnstarAndHide -> R.string.undo_hiding
            },
            title,
        )

    fun toMutations(): List<FfiOutboxMutation> = when (mode) {
        PendingDropMode.DropDiscovery -> listOf(
            FfiOutboxMutation.Drop(
                songId = trackId,
                discoveryTrackId = discoveryTrackId,
                confirmDelete = false,
            ),
        )

        PendingDropMode.DeleteFromLibrary -> listOf(
            FfiOutboxMutation.Drop(
                songId = trackId,
                discoveryTrackId = null,
                confirmDelete = true,
            ),
        )

        PendingDropMode.UnstarAndHide -> listOf(
            FfiOutboxMutation.Unstar(
                songId = trackId,
                discoveryTrackId = null,
            ),
            FfiOutboxMutation.Rate(
                songId = trackId,
                rating = 1u,
                discoveryTrackId = null,
            ),
        )
    }
}
