package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.UiNotice
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.formatFanCount
import org.soulbeet.app.formatRemoteAlbumMeta
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.LoadingSongRow
import org.soulbeet.app.ui.components.SheetList
import org.soulbeet.app.ui.components.SongGap
import org.soulbeet.app.ui.components.SongReach
import org.soulbeet.app.ui.components.WidePage
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.components.sheetSection
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch

/** An album of the catalog. Opening it only shows it. */
@Composable
internal fun RemoteAlbumDetailSheet(
    detail: RemoteAlbumDetailUi,
    state: AppUiState,
    actions: CatalogActions,
    onDismiss: () -> Unit,
    onRetry: () -> Unit,
    onDismissNotice: () -> Unit = {},
    onBackToArtist: (() -> Unit)? = null,
    pickNotice: @Composable () -> Unit = {},
) {
    val album = detail.album
    val states = rememberCatalogStates(state)
    val slot = states.of(album)
    val artistId = album.artistId?.takeIf { it.isNotBlank() }
        ?: detail.tracks.firstNotNullOfOrNull { song -> song.artistId?.takeIf { it.isNotBlank() } }
    CatalogSheet(onDismiss, state.notice, onDismissNotice, pickNotice, contentKey = album.provider to album.id) { wide ->
        sheetSection(spacing = 8.dp) {
            if (onBackToArtist != null && detail.returnToArtist != null) {
                BackToArtist(detail.returnToArtist.name, onBackToArtist)
            }
            CatalogDetailHead(
                title = album.title,
                artist = album.artist,
                imageUrl = album.coverUrl,
                facts = listOf(formatRemoteAlbumMeta(album), providerName(album.provider)),
                slot = slot,
                isAlbum = true,
                folder = state.folder,
                onArtist = { actions.openArtistNamed(artistId, album.artist, album.provider) },
                onSlot = { actions.pressAlbum(album) },
            ) { AlbumEntries(album, slot, state.folder, actions, onAlbumPage = true) }
        }
        when {
            detail.isLoading -> loadingSongs(album.trackCount?.toInt(), R.string.android_search_loading_tracklist)
            detail.error != null -> failed(detail.error, onRetry)
            detail.tracks.isEmpty() -> item { SheetNote(stringResource(R.string.android_search_no_tracks_release)) }
            else -> {
                item(key = "songs") {
                    CatalogSubheading(stringResource(R.string.android_library_cat_tracks)) { CatalogLegend(state.folder, actions) }
                }
                itemsIndexed(detail.tracks, key = { at, song -> "rad_${at}_${acquireTrackKey(song)}" }) { at, song ->
                    val own = states.of(song)
                    CatalogSong(
                        song = song,
                        // Its songs come with the album, so none of them is asked for on its own meanwhile.
                        slot = if (slot is CatalogSlot.Getting && own == CatalogSlot.Get) CatalogSlot.Getting() else own,
                        folder = state.folder,
                        actions = actions,
                        wide = wide,
                        number = at + 1,
                    )
                }
            }
        }
    }
}

/** An artist of the catalog, with the songs heard most and the albums. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RemoteArtistDetailSheet(
    detail: RemoteArtistDetailUi,
    state: AppUiState,
    actions: CatalogActions,
    onDismiss: () -> Unit,
    onRetry: () -> Unit,
    onDismissNotice: () -> Unit = {},
    pickNotice: @Composable () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val loaded = detail.detail
    val artist = loaded?.artist ?: detail.artist
    val states = rememberCatalogStates(state)
    CatalogSheet(onDismiss, state.notice, onDismissNotice, pickNotice, contentKey = artist.provider to artist.id) { wide ->
        sheetSection {
            Row(verticalAlignment = Alignment.CenterVertically) {
                RemoteArtwork(
                    imageUrl = artist.pictureUrl,
                    fallbackTitle = artist.name,
                    size = 64.dp,
                    shape = SoulbeetShapes.full,
                )
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(
                        text = artist.name,
                        style = type.titleMd,
                        color = colors.textPrimary,
                        modifier = Modifier.semantics { heading() },
                    )
                    Text(
                        text = listOfNotNull(
                            artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() },
                            formatFanCount(artist.fanCount),
                            providerName(loaded?.provider ?: artist.provider),
                        ).joinToString(" · "),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
            }
            if (!loaded?.others.isNullOrEmpty()) {
                Text(
                    text = stringResource(R.string.search_other_artists_named, artist.name),
                    style = type.bodySm,
                    color = colors.textMuted,
                    modifier = Modifier.padding(top = 4.dp),
                )
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    loaded?.others.orEmpty().forEach { OtherArtist(it) { actions.openArtist(it) } }
                }
            }
        }
        when {
            detail.isLoading -> loadingSongs(null, R.string.android_search_loading_artist)
            detail.error != null -> failed(detail.error, onRetry)
            loaded == null -> Unit
            loaded.topTracks.isEmpty() && loaded.albums.isEmpty() ->
                item { SheetNote(stringResource(R.string.android_search_artist_empty)) }
            else -> {
                if (loaded.topTracks.isNotEmpty()) {
                    item(key = "songs") {
                        CatalogSubheading(stringResource(R.string.android_search_top_tracks)) { CatalogLegend(state.folder, actions) }
                    }
                    itemsIndexed(loaded.topTracks, key = { at, song -> "att_${at}_${acquireTrackKey(song)}" }) { _, song ->
                        CatalogSong(song, states.of(song), state.folder, actions, wide = wide)
                    }
                }
                if (loaded.albums.isNotEmpty()) {
                    item(key = "albums") {
                        CatalogSubheading(stringResource(R.string.search_albums_eps_singles)) {
                            if (loaded.topTracks.isEmpty()) CatalogLegend(state.folder, actions, songs = false)
                        }
                    }
                    itemsIndexed(loaded.albums, key = { at, album -> "aal_${at}_${album.id}" }) { _, album ->
                        CatalogAlbum(album, states.of(album), state.folder, actions)
                    }
                }
            }
        }
    }
}

/** Everything the catalog knows about a song that belongs to no album. */
@Composable
internal fun RemoteSongSheet(
    song: FfiOnlineTrackMatch,
    state: AppUiState,
    actions: CatalogActions,
    onDismiss: () -> Unit,
    onDismissNotice: () -> Unit = {},
    pickNotice: @Composable () -> Unit = {},
) {
    val slot = rememberCatalogStates(state).of(song)
    CatalogSheet(onDismiss, state.notice, onDismissNotice, pickNotice, contentKey = song.id) {
        sheetSection(spacing = 8.dp) {
            CatalogDetailHead(
                title = song.title,
                artist = song.artist,
                imageUrl = song.coverUrl,
                facts = listOf(
                    song.variantLabel,
                    song.album,
                    song.year?.toString(),
                    song.durationSecs.toLong().takeIf { it > 0L }?.let(FormattingUtils::formatDurationSecs),
                    providerName(song.provider),
                ),
                slot = slot,
                isAlbum = false,
                folder = state.folder,
                onArtist = { actions.openArtistNamed(song.artistId, song.artist, song.provider) },
                onSlot = { actions.pressSong(song) },
            ) { SongEntries(song, slot, state.folder, actions, onAlbumPage = false) }
            Box(Modifier.fillMaxWidth().heightIn(min = 48.dp), contentAlignment = Alignment.CenterEnd) {
                CatalogLegend(state.folder, actions)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CatalogSheet(
    onDismiss: () -> Unit,
    notice: UiNotice?,
    onDismissNotice: () -> Unit,
    pickNotice: @Composable () -> Unit,
    contentKey: Any,
    content: LazyListScope.(wide: Boolean) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        pickNotice()
        BoxWithConstraints {
            val wide = maxWidth >= WidePage
            SheetList(rowSpacing = SongGap, contentKey = contentKey) { content(wide) }
        }
    }
}

@Composable
private fun BackToArtist(name: String, onBack: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Row(
        modifier = Modifier
            .reachesOver(start = SongReach, end = SongReach)
            .clip(SoulbeetShapes.sm)
            .clickable(role = Role.Button, onClick = onBack)
            .heightIn(min = 48.dp)
            .padding(horizontal = SongReach),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = null, tint = colors.leafText, modifier = Modifier.size(18.dp))
        Text(
            text = stringResource(R.string.android_search_back_to_name, name),
            style = LocalSoulbeetTypography.current.bodySm,
            color = colors.leafText,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** Cover, name and artist of what is shown, with the same button and dots as on its row. */
@Composable
private fun CatalogDetailHead(
    title: String,
    artist: String,
    imageUrl: String?,
    facts: List<String?>,
    slot: CatalogSlot,
    isAlbum: Boolean,
    folder: FolderCheck,
    onArtist: () -> Unit,
    onSlot: () -> Unit,
    entries: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Box(Modifier.fillMaxWidth()) {
        Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            RemoteArtwork(
                imageUrl = imageUrl,
                fallbackTitle = title,
                size = 64.dp,
                shape = SoulbeetShapes.sm,
                preferMusicIcon = true,
            )
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = type.titleMd,
                    color = colors.textPrimary,
                    modifier = Modifier.semantics { heading() },
                )
                if (artist.isNotBlank()) {
                    val open = stringResource(R.string.android_search_open_artist_cd)
                    Box(
                        contentAlignment = Alignment.CenterStart,
                        modifier = Modifier
                            .reachesOver(vertical = 14.dp)
                            .clip(SoulbeetShapes.xs)
                            .clickable(role = Role.Button, onClickLabel = open, onClick = onArtist)
                            .heightIn(min = 48.dp),
                    ) {
                        Text(
                            text = artist,
                            style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium),
                            color = colors.leafText,
                        )
                    }
                }
                SlotNote(slot) {
                    Text(
                        text = facts.mapNotNull { fact -> fact?.trim()?.takeIf { it.isNotEmpty() } }.joinToString(" · "),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
            }
            Spacer(Modifier.width(8.dp))
            SlotAndDots(title, artist, slot, isAlbum, folder == FolderCheck.READY, onSlot, entries)
        }
        SlotSeam(slot, Modifier.align(Alignment.BottomStart))
    }
}

@Composable
private fun OtherArtist(artist: FfiOnlineArtistMatch, onOpen: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val about = artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() }
    OutlinedButton(
        onClick = onOpen,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier.heightIn(min = 48.dp),
    ) {
        Text(
            text = if (about == null) artist.name else "${artist.name} ($about)",
            style = LocalSoulbeetTypography.current.bodySm,
            color = colors.textPrimary,
        )
    }
}

/** Holds the place of the songs, so little moves when they come. */
private fun LazyListScope.loadingSongs(count: Int?, label: Int) = item(key = "loading") {
    val name = stringResource(label)
    Column(
        verticalArrangement = Arrangement.spacedBy(SongGap),
        modifier = Modifier
            .padding(top = 48.dp)
            .reachesOver(start = SongReach, end = SongReach)
            .semantics {
                contentDescription = name
                liveRegion = LiveRegionMode.Polite
            },
    ) {
        repeat((count ?: 5).coerceIn(1, 12)) { LoadingSongRow() }
    }
}

private fun LazyListScope.failed(message: String, onRetry: () -> Unit) = item(key = "failed") {
    Column {
        SheetNote(message)
        TextButton(
            onClick = onRetry,
            shape = SoulbeetShapes.sm,
            modifier = Modifier.reachesOver(start = 12.dp).heightIn(min = 48.dp),
        ) {
            Text(
                text = stringResource(R.string.android_common_try_again),
                style = LocalSoulbeetTypography.current.body.copy(fontSize = 14.sp, fontWeight = FontWeight.SemiBold),
                color = LocalSoulbeetColors.current.leafText,
            )
        }
    }
}

@Composable
private fun SheetNote(text: String) {
    Text(
        text = text,
        style = LocalSoulbeetTypography.current.bodySm,
        color = LocalSoulbeetColors.current.textSecondary,
        modifier = Modifier.padding(vertical = 12.dp).semantics { liveRegion = LiveRegionMode.Polite },
    )
}
