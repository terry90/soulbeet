package org.soulbeet.app.data

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import org.soulbeet.app.R
import java.io.File

/**
 * Drops and deletions the server has not confirmed, written down for the next start. A Drop goes
 * out then. A deletion is never carried out from here: it is only written down so that the listener
 * hears that it did not happen.
 */
class WaitingRemovalStore(private val file: File) {
    constructor(context: Context) : this(File(context.filesDir, "waiting_removals.json"))

    private val lock = Any()

    fun remember(account: String, action: PendingDropAction) = update { waiting ->
        waiting.filterNot { it == account to action } + (account to action)
    }

    fun forget(account: String, action: PendingDropAction) = update { waiting ->
        waiting.filterNot { it == account to action }
    }

    fun ofAccount(account: String): List<PendingDropAction> =
        synchronized(lock) { load() }.filter { it.first == account }.map { it.second }

    /** Hands over what one account left and forgets it. */
    fun take(account: String): List<PendingDropAction> = synchronized(lock) {
        ofAccount(account).also { update { waiting -> waiting.filterNot { it.first == account } } }
    }

    private fun update(change: (List<Pair<String, PendingDropAction>>) -> List<Pair<String, PendingDropAction>>) {
        synchronized(lock) {
            val before = load()
            val after = change(before)
            if (after == before) return
            runCatching {
                if (after.isEmpty()) {
                    file.delete()
                    return
                }
                val written = File(file.path + ".tmp")
                written.writeText(JSONArray(after.map { (account, action) -> encode(account, action) }).toString())
                check(written.renameTo(file))
            }.onFailure { android.util.Log.w("SoulbeetUndo", "Failed to write down a waiting removal", it) }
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

    private fun decode(stored: JSONObject) = stored.getString("account") to PendingDropAction(
        trackId = stored.getString("track_id"),
        title = stored.getString("title"),
        discoveryTrackId = if (stored.isNull("discovery_track_id")) null else stored.getString("discovery_track_id"),
        mode = PendingDropMode.valueOf(stored.getString("mode")),
    )
}

/** Says which removals never reached the server. [queued] ones are only known by their number. */
fun notRemovedNotice(context: Context, unsent: List<PendingDropAction>, queued: Int = 0): String? {
    val count = unsent.size + queued
    if (count == 0) return null
    val only = unsent.singleOrNull().takeIf { count == 1 }
        ?: return context.resources.getQuantityString(R.plurals.undo_not_removed, count, count)
    val text = when (only.mode) {
        PendingDropMode.DropDiscovery -> R.string.undo_not_dropped
        PendingDropMode.DeleteFromLibrary -> R.string.undo_not_deleted
        PendingDropMode.UnstarAndHide -> R.string.undo_not_hidden
    }
    return context.getString(text, only.title)
}
