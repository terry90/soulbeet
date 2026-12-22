package org.soulbeet.app.tv

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.normalizeMixSlug
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.media.AutoBrowseTree

internal data class TvCard(
    val id: String,
    val title: String,
    val coverArtId: String?,
    val sleeve: String?,
    val mix: ContextualMixUi? = null,
)

internal data class TvLibrary(val playlists: List<TvCard>, val mixes: List<TvCard>)

private val mixKinds = setOf("discovery", "rolling", "moment", "seasonal")

private fun FfiPlaylist.mixSlug(): String? =
    slug?.takeIf(String::isNotBlank)?.let(::normalizeMixSlug)
        ?: id.takeIf { it.startsWith("mix:") }?.removePrefix("mix:")?.let(::normalizeMixSlug)
        ?: resolvePlaylistSleeveSlug(name, kind = kind)

/** The favorites stand first among the playlists. */
internal const val FAVORITES_CARD = AutoBrowseTree.PLAYLIST_STARRED

/** @param favorites the name of the card with the favorites. Null while there are none. */
internal fun tvLibrary(
    playlists: List<FfiPlaylist>,
    contextual: List<ContextualMixUi>,
    favorites: String? = null,
): TvLibrary {
    // Match the core's personal (user and smart) and curated shelves, without the car's row caps.
    val available = playlists.filter { it.songCount > 0 && it.id.isNotBlank() }.distinctBy { it.id }
    val byId = available.associateBy { it.id }
    val curated = available.filter { it.kind in mixKinds }
    val mixes = mutableListOf<TvCard>()
    val ids = mutableSetOf<String>()
    val slugs = mutableSetOf<String>()
    for (mix in contextual) {
        if (mix.trackCount <= 0 || mix.isPreparing) continue
        val slug = normalizeMixSlug(mix.slug)
        val serverId = mix.navidromePlaylistId?.takeIf(String::isNotBlank)
        if (slug.isEmpty() || serverId in ids || slugs.any { isActiveMixSlug(it, slug) }) continue

        // Sync can materialize a synthetic playlist when the server's ID isn't in this library.
        // Leave the ID null when neither exists so the player fetches tracks by slug.
        val synthetic = "mix:${mix.slug}"
        val local = serverId?.let(byId::get)
            ?: byId[synthetic]
            ?: curated.firstOrNull { it.mixSlug() == slug }
            ?: curated.firstOrNull { isActiveMixSlug(it.mixSlug(), slug) }
        val id = local?.id ?: synthetic
        if (!ids.add(id)) continue
        if (serverId != null) ids.add(serverId)
        slugs.add(slug)
        mixes += TvCard(id, mix.title, null, slug, mix.copy(navidromePlaylistId = local?.id))
    }

    // Stale cached rows must not reintroduce a preparing or empty contextual mix.
    contextual.mapNotNullTo(ids) { it.navidromePlaylistId }
    contextual.mapTo(slugs) { normalizeMixSlug(it.slug) }
    val personal = mutableListOf<TvCard>()
    favorites?.let { personal += TvCard(FAVORITES_CARD, it, null, null) }
    for (playlist in available) {
        if (playlist.id in ids) continue
        if (playlist.kind !in mixKinds) {
            personal += TvCard(playlist.id, playlist.name, playlist.coverArtId, null)
            continue
        }
        val slug = playlist.mixSlug()
        if (slug != null) {
            if (slugs.any { isActiveMixSlug(it, slug) }) continue
            slugs.add(slug)
        }
        val sleeve = resolvePlaylistSleeveSlug(playlist.name, slug, playlist.kind)
        mixes += TvCard(playlist.id, playlist.name, playlist.coverArtId, sleeve)
    }
    return TvLibrary(personal, mixes)
}

// A mix can finish loading after Back, a phone handoff or a new selection.
// Only the currently requested mix can replace the player's queue.
internal class TvCardPlayer(private val scope: CoroutineScope) {
    private var request: Job? = null
    var loading by mutableStateOf(false)
        private set

    fun cancel() {
        request?.cancel()
        request = null
        loading = false
    }

    fun play(card: TvCard, local: (TvCard) -> Unit, fetch: suspend (ContextualMixUi) -> Unit) {
        cancel()
        val mix = card.mix
        if (mix == null || mix.navidromePlaylistId != null) return local(card)
        loading = true
        request = scope.launch {
            fetch(mix)
            loading = false
        }
    }
}

internal fun MainViewModel.playLocalTvCard(card: TvCard) {
    if (card.mix != null) {
        playContextualMix(card.mix)
    } else if (card.id == FAVORITES_CARD) {
        playAllStarredTracks(card.title)
    } else {
        playContainer(AutoBrowseTree.PREFIX_PLAYLIST + card.id, card.title)
    }
}
