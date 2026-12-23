package org.soulbeet.app

import android.content.Context
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.soulbeet.core.DeletionRefusal
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.HeartRefusal
import org.soulbeet.core.RatingRefusal
import org.soulbeet.core.RefusedDeletion
import org.soulbeet.core.RefusedHeart
import org.soulbeet.core.RefusedRating

/** What is known about the favorites beside the songs. */
data class FavoritesStatus(
    /** The account has a music server. Null until it was asked. */
    val linked: Boolean? = null,
    /** The library was fetched at least once, so no favorites means that there are none. */
    val known: Boolean = false,
    /** This device could not read them. The songs shown are from before. */
    val unread: Boolean = false,
    /** The last refresh failed. */
    val outdated: Boolean = false,
)

/** Why no favorite is shown. */
internal enum class NoFavorites {
    /** The connection or the songs are not known yet. */
    LOADING,
    /** No music server is linked, so there is nothing to ask. */
    UNLINKED,
    /** They cannot be asked for in this mode, and none are saved here. */
    OFFLINE,
    FAILED,
    /** The server said that there are none. */
    NONE,
}

internal val AppUiState.favoritesFailed: Boolean
    get() = favorites.unread || favorites.outdated

internal fun AppUiState.noFavorites(): NoFavorites = when {
    !hasLoadedLibrarySnapshot || isCompletingInitialSync -> NoFavorites.LOADING
    favorites.linked == false -> NoFavorites.UNLINKED
    config.offlineOnly -> NoFavorites.OFFLINE
    favoritesFailed -> NoFavorites.FAILED
    favorites.linked == true && favorites.known -> NoFavorites.NONE
    else -> NoFavorites.LOADING
}

/** Every name the list of favorites had as the source of what plays, also in other languages. */
private val FAVORITES_NAMES =
    setOf("starred", "starred favorites", "favorites", "favoriten", "favoris", "favoritos", "избранное")

internal fun isFavoritesName(source: String): Boolean = source.trim().lowercase() in FAVORITES_NAMES

/**
 * Hearts that were pressed and are not saved yet. They are saved one after the other, and a list
 * that was read before one of them was saved is shown with it.
 */
internal class HeartPresses {
    /** What the screens show of it. */
    class Press(val songId: String, val show: (AppUiState) -> AppUiState)

    private val waiting = CopyOnWriteArrayList<Press>()

    /** Saved since the last read began, which may not know them. */
    private val saved = CopyOnWriteArrayList<Press>()
    private val order = Mutex()

    fun add(songId: String, show: (AppUiState) -> AppUiState) = Press(songId, show).also(waiting::add)

    fun waitsFor(songId: String): Boolean = waiting.any { it.songId == songId }

    suspend fun save(press: Press, send: suspend () -> Boolean): Boolean = try {
        order.withLock { send() }.also { if (it) saved.add(press) }
    } finally {
        waiting.remove(press)
    }

    /** Pressed and saved in another place, such as the notification. */
    fun addSaved(songId: String, show: (AppUiState) -> AppUiState) {
        saved.add(Press(songId, show))
    }

    /** Runs [then] once every press until now is saved. */
    suspend fun afterThem(then: suspend () -> Unit) = order.withLock { then() }

    /** The library is read from here on. Only the read that began last is shown. */
    fun beginRead() = saved.clear()

    fun over(state: AppUiState): AppUiState = (saved + waiting).fold(state) { shown, press -> press.show(shown) }
}

/** The songs of Quick Play on Home: what the listener loves, and what is saved on this device. */
internal fun quickPlay(favorites: List<FfiTrack>, saved: List<FfiTrack>): List<FfiTrack> =
    (favorites.take(8) + saved.take(8)).distinctBy { it.id }.take(12)

/** One notice for all [hearts] that went back at the same time. */
internal fun heartsBackText(context: Context, hearts: List<RefusedHeart>): String? {
    val first = hearts.firstOrNull() ?: return null
    val reason = context.getString(
        when {
            // Holds for a song that is gone, too.
            hearts.any { it.reason != first.reason } -> R.string.player_heart_reason_refused
            first.reason == HeartRefusal.REFUSED -> R.string.player_heart_reason_refused
            first.reason == HeartRefusal.UNSENT -> R.string.player_heart_reason_unsent
            hearts.size > 1 -> R.string.player_hearts_reason_gone
            else -> R.string.player_heart_reason_gone
        },
    )
    if (hearts.size > 1) {
        return context.resources.getQuantityString(R.plurals.player_hearts_failed, hearts.size, hearts.size, reason)
    }
    val text = if (first.starred) R.string.player_heart_add_failed else R.string.player_heart_remove_failed
    return context.getString(text, first.title, reason)
}

/** One notice for all [songs] that were not deleted at the same time. */
internal fun undeletedText(context: Context, songs: List<RefusedDeletion>): String? {
    val first = songs.firstOrNull() ?: return null
    val reason = context.getString(
        when {
            songs.any { it.reason != first.reason } -> R.string.player_heart_reason_refused
            first.reason == DeletionRefusal.NOT_REMOVED -> R.string.errors_code_delete_failed
            first.reason == DeletionRefusal.UNSENT -> R.string.player_heart_reason_unsent
            else -> R.string.player_heart_reason_refused
        },
    )
    if (songs.size > 1) {
        return context.resources.getQuantityString(R.plurals.undo_deletes_failed, songs.size, songs.size, reason)
    }
    return context.getString(R.string.undo_delete_failed, reason, first.title)
}

/** One notice for all [ratings] that waited and were not sent. */
internal fun unsentRatingsText(context: Context, ratings: List<RefusedRating>): String? {
    val first = ratings.firstOrNull() ?: return null
    if (ratings.size > 1) {
        return context.resources.getQuantityString(R.plurals.player_ratings_not_sent, ratings.size, ratings.size)
    }
    val text = when (first.reason) {
        RatingRefusal.NEWER -> R.string.player_rating_newer_kept
        RatingRefusal.UNSURE -> R.string.player_rating_old_star_not_sent
    }
    return context.getString(text, first.title)
}

/** A heart keeps a song of Discovery. [song] is for when no list has it. */
internal fun showHeart(
    state: AppUiState,
    songId: String,
    starred: Boolean,
    song: FfiTrack? = null,
): AppUiState = patchTrackAcrossUiState(
    state = state,
    songId = songId,
    starred = starred,
    rating = null,
    kept = if (starred) true else null,
    dropped = false,
    song = song,
)
