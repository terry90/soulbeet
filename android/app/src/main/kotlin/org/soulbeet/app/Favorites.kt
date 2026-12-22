package org.soulbeet.app

import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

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
 * that was read before one of them is shown with it.
 */
internal class HeartPresses {
    class Press(val songId: String, val starred: Boolean)

    private val waiting = CopyOnWriteArrayList<Press>()
    private val order = Mutex()

    fun add(songId: String, starred: Boolean) = Press(songId, starred).also(waiting::add)

    fun waitsFor(songId: String): Boolean = waiting.any { it.songId == songId }

    suspend fun save(press: Press, send: suspend () -> Boolean): Boolean = try {
        order.withLock { send() }
    } finally {
        waiting.remove(press)
    }

    fun over(state: AppUiState): AppUiState = waiting.fold(state) { shown, press ->
        showHeart(shown, press.songId, press.starred)
    }
}

/** A heart keeps a song of Discovery. */
internal fun showHeart(state: AppUiState, songId: String, starred: Boolean): AppUiState = patchTrackAcrossUiState(
    state = state,
    songId = songId,
    starred = starred,
    rating = null,
    kept = if (starred) true else null,
    dropped = false,
)
