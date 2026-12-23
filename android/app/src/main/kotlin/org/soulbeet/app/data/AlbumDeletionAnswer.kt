package org.soulbeet.app.data

import android.content.Context
import androidx.annotation.StringRes
import java.io.IOException
import org.soulbeet.app.R

/** An answer that is no success, with the server's own reason in [code] if it was the server. */
class ServerAnswerException(val status: Int, val code: String? = null) : IOException("HTTP $status $code") {
    /** The server says that it did nothing. After every other failure it can have done what was asked. */
    val refused: Boolean get() = status in 400..499 && status != 404 && status != 410 && code != "unknown_handle"
}

/** Whether a proxy, or nobody at all, answered for the server. It can still be at work. */
internal fun Throwable.serverIsAway(): Boolean = this !is ServerAnswerException || status in 502..504

/** The pauses before each look at an album whose deletion got no clear answer, in milliseconds. */
internal fun deletionLooks(serverIsAway: Boolean): List<Long> =
    listOf(0L, 2_000L, 5_000L, 10_000L, 20_000L, 30_000L).take(if (serverIsAway) 6 else 1)

/** What a deletion did to the album [name]. The server says it in English only. */
internal fun AlbumCurationResultUi.words(context: Context, name: String): String {
    val deleted = deletedTracks + droppedDiscoveryTracks
    val all = deleted + protectedTracks + blockedTracks
    return when (deleted) {
        all -> context.getString(R.string.library_album_deleted_toast, name)
        0 -> context.getString(R.string.library_kept_hidden_toast, name)
        else -> context.getString(R.string.library_partly_deleted_toast, deleted, all, name)
    }
}

/**
 * Why the album [name] is not gone. [stillThere] when the app looked after the deletion and found it:
 * then the server can be reached, whatever this error says.
 */
internal fun Throwable.deletionWords(context: Context, name: String, stillThere: Boolean): String =
    if (stillThere) context.getString(R.string.library_album_still_there_toast, name)
    else "${context.getString(deletionFailure(this))} ($name)"

/** Why the server did not delete something. */
@StringRes
internal fun deletionFailure(error: Throwable): Int = when {
    error.serverIsAway() -> R.string.errors_server_unreachable
    error !is ServerAnswerException -> R.string.errors_try_again
    error.status == 401 -> R.string.errors_session_expired
    else -> when (error.code) {
        "delete_path_unresolved" -> R.string.errors_code_delete_path_unresolved
        "delete_outside_library" -> R.string.errors_code_delete_outside_library
        "delete_not_a_track" -> R.string.errors_code_delete_not_a_track
        "delete_blocked_by_other_user" -> R.string.errors_code_delete_blocked_by_other_user
        "delete_veto_unknown" -> R.string.errors_code_delete_veto_unknown
        "delete_in_use" -> R.string.errors_code_delete_in_use
        "delete_changed_since_preview" -> R.string.errors_code_delete_changed_since_preview
        "delete_failed" -> R.string.errors_code_delete_failed
        "rate_limited" -> R.string.errors_code_rate_limited
        else -> if (error.status == 429) R.string.errors_code_rate_limited else R.string.errors_try_again
    }
}
