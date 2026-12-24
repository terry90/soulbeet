package org.soulbeet.app.data

import android.content.Context
import kotlinx.coroutines.Job
import org.json.JSONArray
import org.json.JSONObject
import org.soulbeet.app.R
import java.io.File

/**
 * Drops and deletions the server has not confirmed, written down for the next start. A Drop goes
 * out then. A deletion is never carried out from here: it is only written down so that the listener
 * hears that it did not happen. The app has one, because its process outlives a closed screen.
 */
class WaitingRemovalStore(private val file: File) {
    constructor(context: Context) : this(File(context.filesDir, "waiting_removals.json"))

    private val lock = Any()

    /** What the last screen is still sending. The next one reads the notes after that. */
    @Volatile
    var leaving: Job? = null

    fun remember(account: String, action: PendingDropAction) = update { waiting ->
        waiting.filterNot { it == account to action } + (account to action)
    }

    /** False if nothing was written down. */
    fun forget(account: String, action: PendingDropAction): Boolean = update { waiting ->
        waiting.filterNot { it == account to action }
    }

    fun ofAccount(account: String): List<PendingDropAction> =
        synchronized(lock) { load() }.filter { it.first == account }.map { it.second }

    private fun update(
        change: (List<Pair<String, PendingDropAction>>) -> List<Pair<String, PendingDropAction>>,
    ): Boolean {
        synchronized(lock) {
            val before = load()
            val after = change(before)
            if (after == before) return false
            runCatching {
                if (after.isEmpty()) {
                    file.delete()
                    return true
                }
                val written = File(file.path + ".tmp")
                written.writeText(JSONArray(after.map { (account, action) -> encode(account, action) }).toString())
                check(written.renameTo(file))
            }.onFailure { android.util.Log.w("SoulbeetUndo", "Failed to write down a waiting removal", it) }
            return true
        }
    }

    private fun load(): List<Pair<String, PendingDropAction>> = runCatching {
        val stored = JSONArray(file.readText())
        (0 until stored.length()).map { decode(stored.getJSONObject(it)) }
    }.getOrDefault(emptyList())

    private fun encode(account: String, action: PendingDropAction) = JSONObject()
        .put("account", account)
        .put("track_id", action.trackId)
        .put("discovery_track_id", action.discoveryTrackId ?: JSONObject.NULL)
        .put("title", action.title)
        .put("mode", action.mode.name)
        .put("seasonal", action.isSeasonal)

    private fun decode(stored: JSONObject) = stored.getString("account") to PendingDropAction(
        trackId = stored.getString("track_id"),
        title = stored.getString("title"),
        discoveryTrackId = if (stored.isNull("discovery_track_id")) null else stored.getString("discovery_track_id"),
        mode = PendingDropMode.valueOf(stored.getString("mode")),
        // Notes from before this app knew seasonal songs do not have it.
        isSeasonal = stored.optBoolean("seasonal"),
    )
}

/** Says which removals did not happen. */
fun notRemovedNotice(context: Context, unsent: List<PendingDropAction>): String? {
    if (unsent.isEmpty()) return null
    val only = unsent.singleOrNull()
        ?: return context.resources.getQuantityString(R.plurals.undo_not_removed, unsent.size, unsent.size)
    val text = when (only.mode) {
        PendingDropMode.DropDiscovery ->
            if (only.isSeasonal) R.string.undo_not_removed_from_mix else R.string.undo_not_dropped
        PendingDropMode.DeleteFromLibrary -> R.string.undo_not_deleted
        PendingDropMode.UnstarAndHide -> R.string.undo_not_hidden
    }
    return context.getString(text, only.title)
}
