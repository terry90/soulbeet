package org.soulbeet.app.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import org.soulbeet.app.R
import org.soulbeet.core.FfiTrack

/** The ids of the songs that can go into a playlist. A song that is not in the library would leave it again. */
internal fun List<FfiTrack>.forPlaylist(): List<String> =
    filter { !it.isDiscovery && it.id.isNotBlank() }.map { it.id }

/** What the menu says when some songs of the list cannot go into a playlist. */
@Composable
internal fun playlistHint(tracks: List<FfiTrack>): String? = when {
    tracks.none { it.isDiscovery } -> null
    tracks.forPlaylist().isEmpty() -> stringResource(R.string.playlists_no_library_songs)
    else -> stringResource(R.string.playlists_only_library_songs)
}
