package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.CheckCircle
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import coil.compose.SubcomposeAsyncImage
import coil.request.ImageRequest
import org.soulbeet.app.AlbumDownloadState
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ManualSourcePickerUiState
import org.soulbeet.app.R
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.TrackAcquireState
import org.soulbeet.app.UiNotice
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.ManualSourceGroupUi
import org.soulbeet.app.formatFanCount
import org.soulbeet.app.formatReleaseYear
import org.soulbeet.app.formatRemoteAlbumMeta
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.localizedLabel
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.PlaylistArtwork
import org.soulbeet.app.ui.components.SeamLightBar
import org.soulbeet.app.ui.components.SheetNoticeBanner
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.TrackIndexCell
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.app.ui.components.tabIcon
import org.soulbeet.app.ui.components.tabListPadding
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack
import java.util.Locale

private val QUICK_MOOD_PILLS = listOf(
    "Synthpop",
    "French Electro",
    "Late Night Jazz",
    "Ambient Focus",
    "Drive Rock",
    "Indie Chill",
)

@OptIn(ExperimentalLayoutApi::class, ExperimentalFoundationApi::class)
@Composable
fun SearchScreen(
    state: AppUiState,
    artAuthority: String,
    bottomContentPadding: PaddingValues,
    onQueryChange: (String) -> Unit,
    onSubmitQuery: (String) -> Unit,
    onClearRecents: () -> Unit,
    onSelectFilter: (SearchFilter) -> Unit,
    onPlayTrack: (FfiTrack) -> Unit,
    onStarTrack: (FfiTrack) -> Unit,
    onAddToPlaylist: (FfiTrack) -> Unit,
    onShareTrack: (FfiTrack) -> Unit,
    onPlayNextTrack: ((FfiTrack) -> Unit)? = null,
    onAddTrackToQueue: ((FfiTrack) -> Unit)? = null,
    onStartTrackRadio: ((FfiTrack) -> Unit)? = null,
    onSoundProfileTrack: ((FfiTrack) -> Unit)? = null,
    onGoToTrackAlbum: ((FfiTrack) -> Unit)? = null,
    onGoToTrackArtist: ((FfiTrack) -> Unit)? = null,
    onOpenAlbum: (FfiAlbum) -> Unit,
    onOpenArtist: (FfiArtist) -> Unit,
    onOpenPlaylist: (FfiPlaylist) -> Unit,
    onAcquireTrack: (FfiOnlineTrackMatch) -> Unit,
    onOpenRemoteAlbum: (FfiOnlineAlbumMatch) -> Unit,
    onOpenRemoteArtist: (FfiOnlineArtistMatch) -> Unit,
    onSearchDeepCatalog: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val focusManager = LocalFocusManager.current
    val trimmedQuery = state.searchQuery.trim()
    val results = state.searchResults?.takeIf { res ->
        val rq = res.query.trim()
        trimmedQuery.isNotEmpty() && rq.isNotEmpty() && (
            rq.equals(trimmedQuery, ignoreCase = true) ||
                trimmedQuery.startsWith(rq, ignoreCase = true) ||
                rq.startsWith(trimmedQuery, ignoreCase = true)
            )
    }

    var queryFocused by remember { mutableStateOf(false) }
    val controls: @Composable (Boolean) -> Unit = { inline ->
        val controlWidth = Modifier.fillMaxWidth(if (inline) 0.49f else 1f)
        FlowRow(
            modifier = Modifier
                .fillMaxWidth()
                .background(colors.canvas)
                .pointerInput(Unit) {} // Block taps on hidden results between the pinned controls.
                .padding(vertical = if (inline) 4.dp else 8.dp),
            maxItemsInEachRow = if (inline) 2 else 1,
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            OutlinedTextField(
                value = state.searchQuery,
                onValueChange = onQueryChange,
                placeholder = {
                    Text(
                        text = stringResource(
                            if (state.config.offlineOnly) {
                                R.string.android_search_placeholder_offline
                            } else {
                                R.string.android_search_placeholder_online
                            },
                        ),
                        style = type.body,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                leadingIcon = {
                    Icon(
                        imageVector = AppTab.SEARCH.tabIcon(),
                        contentDescription = null,
                        tint = colors.textMuted,
                    )
                },
                trailingIcon = {
                    if (state.searchQuery.isNotEmpty()) {
                        IconButton(
                            onClick = { onQueryChange("") },
                            modifier = Modifier.size(48.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Close,
                                contentDescription = stringResource(R.string.android_search_clear_cd),
                                tint = colors.textSecondary,
                            )
                        }
                    }
                },
                singleLine = true,
                shape = SoulbeetShapes.full,
                colors = OutlinedTextFieldDefaults.colors(
                    focusedBorderColor = colors.leafSolid,
                    unfocusedBorderColor = colors.borderDefault,
                    focusedContainerColor = colors.surfaceHighest,
                    unfocusedContainerColor = colors.surface,
                    focusedTextColor = colors.textPrimary,
                    unfocusedTextColor = colors.textPrimary,
                    cursorColor = colors.leafSolid,
                ),
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                keyboardActions = KeyboardActions(
                    onSearch = {
                        focusManager.clearFocus()
                        onSubmitQuery(state.searchQuery)
                    },
                ),
                modifier = controlWidth.onFocusChanged { queryFocused = it.isFocused },
            )

            LazyRow(
                modifier = controlWidth.align(Alignment.CenterVertically),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(SearchFilter.entries) { filter ->
                    val selected = state.searchFilter == filter
                    Surface(
                        onClick = { onSelectFilter(filter) },
                        color = if (selected) colors.leafSurface else colors.surfaceHigh,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(
                            1.dp,
                            if (selected) colors.leafText.copy(alpha = 0.45f) else colors.borderSubtle,
                        ),
                        modifier = Modifier.heightIn(min = 48.dp),
                    ) {
                        Box(
                            modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = filter.localizedLabel(),
                                style = type.bodySm,
                                color = if (selected) colors.leafText else colors.textSecondary,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }

        SeamLightBar(active = state.isSearching)
    }

    BoxWithConstraints(modifier = modifier.fillMaxSize()) {
        val listState = rememberLazyListState()
        // Keep room for the controls and a complete result above the player.
        val pinControls = maxHeight - bottomContentPadding.calculateBottomPadding() >= 240.dp
        val inline = !pinControls && maxWidth >= 640.dp
        val header: @Composable LazyItemScope.() -> Unit = { controls(inline) }
        LaunchedEffect(pinControls) {
            if (!pinControls && queryFocused) listState.scrollToItem(0)
        }

        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            state = listState,
            contentPadding = bottomContentPadding.tabListPadding(top = 0.dp),
            verticalArrangement = Arrangement.spacedBy(if (inline) 8.dp else 14.dp),
        ) {
            if (pinControls) {
                stickyHeader(key = "search_controls", content = header)
            } else {
                item(key = "search_controls", content = header)
            }
            if (state.searchQuery.isBlank()) {
                if (state.config.recentSearches.isNotEmpty()) {
                    item(key = "recent_searches") {
                        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = stringResource(R.string.android_search_recent),
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                )
                                TextButton(onClick = onClearRecents) {
                                    Text(stringResource(R.string.android_common_clear), style = type.monoSm, color = colors.textMuted)
                                }
                            }
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                state.config.recentSearches.forEach { recent ->
                                    Surface(
                                        onClick = {
                                            focusManager.clearFocus()
                                            onSubmitQuery(recent)
                                        },
                                        color = colors.surface,
                                        shape = SoulbeetShapes.full,
                                        border = BorderStroke(1.dp, colors.borderSubtle),
                                        modifier = Modifier.heightIn(min = 48.dp),
                                    ) {
                                        Row(
                                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
                                            verticalAlignment = Alignment.CenterVertically,
                                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            Icon(
                                                imageVector = Icons.Filled.History,
                                                contentDescription = null,
                                                tint = colors.textMuted,
                                                modifier = Modifier.size(16.dp),
                                            )
                                            Text(
                                                text = recent,
                                                style = type.bodySm,
                                                color = colors.textPrimary,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                item(key = "quick_moods") {
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Text(
                            text = stringResource(R.string.android_search_quick_moods),
                            style = type.titleMd,
                            color = colors.textPrimary,
                        )
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            QUICK_MOOD_PILLS.forEach { mood ->
                                Surface(
                                    onClick = {
                                        focusManager.clearFocus()
                                        onSubmitQuery(mood)
                                    },
                                    color = colors.surfaceHigh,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.borderDefault),
                                    modifier = Modifier.heightIn(min = 48.dp),
                                ) {
                                    Box(
                                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        Text(
                                            text = mood,
                                            style = type.bodySm,
                                            color = colors.textPrimary,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                val showTracks = state.searchFilter == SearchFilter.ALL || state.searchFilter == SearchFilter.TRACKS
                val showAlbums = state.searchFilter == SearchFilter.ALL || state.searchFilter == SearchFilter.ALBUMS
                val showArtists = state.searchFilter == SearchFilter.ALL || state.searchFilter == SearchFilter.ARTISTS
                val showPlaylists = state.searchFilter == SearchFilter.ALL
                val showCatalog = !state.config.offlineOnly

                val localArtists = if (showArtists) results?.localArtists.orEmpty() else emptyList()
                val localTracks = if (showTracks) results?.localTracks.orEmpty() else emptyList()
                val localAlbums = if (showAlbums) results?.localAlbums.orEmpty() else emptyList()
                val matchingPlaylists = if (showPlaylists) {
                    val q = trimmedQuery.lowercase(Locale.ROOT)
                    state.playlists.filter { it.name.lowercase(Locale.ROOT).contains(q) }
                } else {
                    emptyList()
                }

                val onlineArtists = if (showCatalog && showArtists) results?.onlineArtists.orEmpty() else emptyList()
                val onlineTracks = if (showCatalog && showTracks) results?.onlineTracks.orEmpty() else emptyList()
                val onlineAlbums = if (showCatalog && showAlbums) results?.onlineAlbums.orEmpty() else emptyList()

                val isWaitingForQueryResults = results == null && state.isSearching
                val hasLibraryHits = localArtists.isNotEmpty() ||
                    localTracks.isNotEmpty() ||
                    localAlbums.isNotEmpty() ||
                    matchingPlaylists.isNotEmpty()
                val hasCatalogHits = onlineArtists.isNotEmpty() ||
                    onlineTracks.isNotEmpty() ||
                    onlineAlbums.isNotEmpty()

                if (results != null) {
                    item(key = "search_telemetry") {
                        val localTotal = results.localTracks.size + results.localAlbums.size + results.localArtists.size
                        val catalogTotal = results.onlineTracks.size + results.onlineAlbums.size + results.onlineArtists.size
                        val telemetryText = when {
                            state.config.offlineOnly -> stringResource(
                                R.string.android_search_telemetry_offline,
                                results.elapsedMs.toString(),
                                localTotal.toString(),
                            )
                            state.isSearchingRemote -> stringResource(
                                R.string.android_search_telemetry_searching,
                                results.elapsedMs.toString(),
                                localTotal.toString(),
                            )
                            else -> stringResource(
                                R.string.android_search_telemetry_catalog,
                                results.elapsedMs.toString(),
                                localTotal.toString(),
                                catalogTotal.toString(),
                            )
                        }
                        Text(
                            text = telemetryText,
                            style = type.monoXs,
                            color = colors.textMuted,
                        )
                    }
                }

                // =============================================================
                // Section 1: In Your Library (instant local FTS5)
                // =============================================================
                if (hasLibraryHits) {
                    item(key = "header_library_section") {
                        Text(
                            text = stringResource(R.string.android_common_in_your_library),
                            style = type.titleMd,
                            color = colors.textPrimary,
                        )
                    }

                    if (localArtists.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_local_artists") {
                                Text(text = stringResource(R.string.android_search_artists_upper), style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        items(localArtists.take(if (state.searchFilter == SearchFilter.ARTISTS) 25 else 6), key = { "ar_${it.id}" }) { artist ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 56.dp)
                                    .clip(SoulbeetShapes.sm)
                                    .clickable { onOpenArtist(artist) }
                                    .padding(horizontal = 4.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                TrackArtwork(
                                    coverArtId = artist.coverArtId,
                                    artAuthority = artAuthority,
                                    fallbackTitle = artist.name,
                                    size = 44.dp,
                                    shape = SoulbeetShapes.full,
                                    fallbackKind = ArtworkFallbackKind.ARTIST,
                                )
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = artist.name,
                                        style = type.body,
                                        color = colors.textPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = pluralStringResource(
                                            R.plurals.android_plural_albums,
                                            artist.albumCount.toInt(),
                                            artist.albumCount.toInt(),
                                        ),
                                        style = type.monoSm,
                                        color = colors.textMuted,
                                    )
                                }
                                Icon(
                                    imageVector = Icons.Filled.ChevronRight,
                                    contentDescription = null,
                                    tint = colors.textMuted,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }

                    if (localTracks.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_local_tracks") {
                                Text(text = stringResource(R.string.android_search_tracks_upper), style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        items(localTracks.take(if (state.searchFilter == SearchFilter.TRACKS) 30 else 10), key = { "lt_${it.id}" }) { track ->
                            val isCached = state.offlineTrackIds.contains(track.id)
                            TrackRow(
                                title = track.title,
                                artist = track.artistName,
                                durationSecs = track.durationSecs,
                                coverArtId = track.coverArtId,
                                artAuthority = artAuthority,
                                isPlaying = state.playback.currentTrackId == track.id,
                                isOfflineCached = isCached,
                                isUnavailableOffline = state.config.offlineOnly && !isCached,
                                isPendingDiscovery = track.isDiscovery,
                                isStarred = track.starred,
                                userRating = track.userRating.toInt(),
                                onClick = { onPlayTrack(track) },
                                onStarClick = { onStarTrack(track) },
                                onAddToPlaylistClick = { onAddToPlaylist(track) },
                                onShareClick = if (!track.isDiscovery) ({ onShareTrack(track) }) else null,
                                onPlayNextClick = onPlayNextTrack?.let { cb -> { cb(track) } },
                                onAddToQueueClick = onAddTrackToQueue?.let { cb -> { cb(track) } },
                                onStartRadioClick = onStartTrackRadio?.let { cb -> { cb(track) } },
                                onSoundProfileClick = onSoundProfileTrack?.let { cb -> { cb(track) } },
                                onGoToAlbumClick = if (onGoToTrackAlbum != null && !track.albumId.isNullOrBlank()) ({ onGoToTrackAlbum(track) }) else null,
                                onGoToArtistClick = if (onGoToTrackArtist != null && !track.artistId.isNullOrBlank()) ({ onGoToTrackArtist(track) }) else null,
                            )
                        }
                    }

                    if (localAlbums.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_local_albums") {
                                Text(text = stringResource(R.string.android_search_albums_upper), style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        items(localAlbums.take(if (state.searchFilter == SearchFilter.ALBUMS) 25 else 6), key = { "al_${it.id}" }) { album ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 56.dp)
                                    .clip(SoulbeetShapes.sm)
                                    .clickable { onOpenAlbum(album) }
                                    .padding(horizontal = 4.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                TrackArtwork(
                                    coverArtId = album.coverArtId,
                                    artAuthority = artAuthority,
                                    fallbackTitle = album.name,
                                    size = 44.dp,
                                    shape = SoulbeetShapes.xs,
                                    fallbackKind = ArtworkFallbackKind.ALBUM,
                                )
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = album.name,
                                        style = type.body,
                                        color = colors.textPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = buildString {
                                            append(album.artistName)
                                            album.year?.let { y -> append(" · $y") }
                                        },
                                        style = type.bodySm,
                                        color = colors.textSecondary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                Icon(
                                    imageVector = Icons.Filled.ChevronRight,
                                    contentDescription = null,
                                    tint = colors.textMuted,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }

                    if (matchingPlaylists.isNotEmpty()) {
                        item(key = "sub_local_playlists") {
                            Text(text = stringResource(R.string.android_search_playlists_upper), style = type.monoXs, color = colors.textMuted)
                        }
                        items(matchingPlaylists.take(8), key = { "pl_${it.id}" }) { pl ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 56.dp)
                                    .clip(SoulbeetShapes.sm)
                                    .clickable { onOpenPlaylist(pl) }
                                    .padding(horizontal = 4.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                PlaylistArtwork(
                                    name = pl.name,
                                    coverArtId = pl.coverArtId,
                                    artAuthority = artAuthority,
                                    size = 44.dp,
                                    slug = pl.slug,
                                    kind = pl.kind,
                                    shape = SoulbeetShapes.xs,
                                )
                                Spacer(modifier = Modifier.width(12.dp))
                                Column(modifier = Modifier.weight(1f)) {
                                    Text(
                                        text = pl.name,
                                        style = type.body,
                                        color = colors.textPrimary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                    Text(
                                        text = pluralStringResource(
                                            R.plurals.android_plural_tracks,
                                            pl.songCount.toInt(),
                                            pl.songCount.toInt(),
                                        ),
                                        style = type.monoSm,
                                        color = colors.textMuted,
                                    )
                                }
                                Icon(
                                    imageVector = Icons.Filled.ChevronRight,
                                    contentDescription = null,
                                    tint = colors.textMuted,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }
                }

                if (isWaitingForQueryResults) {
                    item(key = "searching_query") {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 24.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(modifier = Modifier.width(10.dp))
                            Text(
                                text = stringResource(
                                    if (state.config.offlineOnly) {
                                        R.string.android_search_searching_library
                                    } else {
                                        R.string.android_search_searching
                                    },
                                ),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                }

                // =============================================================
                // Section 2: Remote Catalog (debounced Deezer / MusicBrainz)
                // =============================================================
                if (!isWaitingForQueryResults && showCatalog && (state.isSearchingRemote || hasCatalogHits || state.remoteSearchError != null)) {
                    item(key = "header_remote_catalog") {
                        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            if (hasLibraryHits) {
                                HorizontalDivider(
                                    color = colors.borderSubtle,
                                    modifier = Modifier.padding(bottom = 8.dp),
                                )
                            }
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.SpaceBetween,
                            ) {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                                ) {
                                    Text(
                                        text = stringResource(R.string.android_search_catalog),
                                        style = type.titleMd,
                                        color = colors.textPrimary,
                                    )
                                    results?.remoteProvider?.takeIf { it.isNotBlank() && !state.isSearchingRemote }?.let { provider ->
                                        Surface(
                                            color = colors.surfaceHigh,
                                            shape = SoulbeetShapes.full,
                                            border = BorderStroke(1.dp, colors.borderSubtle),
                                        ) {
                                            Text(
                                                text = provider.uppercase(Locale.ROOT),
                                                style = type.monoXs,
                                                color = colors.textMuted,
                                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                            )
                                        }
                                    }
                                }

                                if (state.isSearchingRemote) {
                                    Row(
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        CircularProgressIndicator(
                                            color = colors.leafSolid,
                                            strokeWidth = 2.dp,
                                            modifier = Modifier.size(14.dp),
                                        )
                                        Text(
                                            text = stringResource(R.string.android_search_searching_catalog),
                                            style = type.monoXs,
                                            color = colors.textMuted,
                                        )
                                    }
                                }
                            }

                            if (hasCatalogHits && !state.isSearchingRemote) {
                                Text(
                                    text = stringResource(R.string.android_search_catalog_hint),
                                    style = type.bodySm,
                                    color = colors.textMuted,
                                )
                            }
                        }
                    }

                    if (!state.remoteSearchError.isNullOrBlank() && !state.isSearchingRemote) {
                        item(key = "remote_search_error") {
                            Surface(
                                color = colors.crimsonSurface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                            ) {
                                Text(
                                    text = state.remoteSearchError,
                                    style = type.bodySm,
                                    color = colors.crimsonText,
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(14.dp),
                                )
                            }
                        }
                    }

                    // Remote Artists: horizontal scrollable circular avatar cards
                    if (onlineArtists.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_remote_artists") {
                                Text(text = stringResource(R.string.android_search_artists_upper), style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        item(key = "remote_artists_row") {
                            LazyRow(
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                                contentPadding = PaddingValues(vertical = 2.dp),
                            ) {
                                itemsIndexed(
                                    onlineArtists,
                                    key = { idx, artist -> "rar_${idx}_${artist.id}" },
                                ) { _, artist ->
                                    RemoteArtistCard(
                                        artist = artist,
                                        onClick = { onOpenRemoteArtist(artist) },
                                    )
                                }
                            }
                        }
                    }

                    // Remote Tracks: clean rows with cover art, variant badge, duration, and 1-tap Acquire & Play
                    if (onlineTracks.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_remote_tracks") {
                                Text(text = stringResource(R.string.android_search_tracks_upper), style = type.monoXs, color = colors.textMuted)
                            }
                        }
                        itemsIndexed(
                            onlineTracks,
                            key = { idx, match -> "rtr_${idx}_${acquireTrackKey(match)}" },
                        ) { _, match ->
                            RemoteTrackRow(
                                match = match,
                                acquireState = state.effectiveTrackAcquireState(match),
                                onClick = { onAcquireTrack(match) },
                            )
                        }
                    }

                    // Remote Albums: horizontal carousel under All, 2-column grid under Albums
                    if (onlineAlbums.isNotEmpty()) {
                        if (state.searchFilter == SearchFilter.ALL) {
                            item(key = "sub_remote_albums") {
                                Text(text = stringResource(R.string.android_search_albums_upper), style = type.monoXs, color = colors.textMuted)
                            }
                            item(key = "remote_albums_row") {
                                LazyRow(
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    contentPadding = PaddingValues(vertical = 2.dp),
                                ) {
                                    itemsIndexed(
                                        onlineAlbums,
                                        key = { idx, album -> "ral_${idx}_${album.id}" },
                                    ) { _, album ->
                                        RemoteAlbumCard(
                                            album = album,
                                            onClick = { onOpenRemoteAlbum(album) },
                                            modifier = Modifier.width(144.dp),
                                        )
                                    }
                                }
                            }
                        } else {
                            val albumRows = onlineAlbums.chunked(2)
                            itemsIndexed(
                                albumRows,
                                key = { idx, row -> "ral_grid_${idx}_${row.first().id}" },
                            ) { _, pair ->
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                ) {
                                    pair.forEach { album ->
                                        RemoteAlbumCard(
                                            album = album,
                                            onClick = { onOpenRemoteAlbum(album) },
                                            modifier = Modifier.weight(1f),
                                        )
                                    }
                                    if (pair.size == 1) {
                                        Spacer(modifier = Modifier.weight(1f))
                                    }
                                }
                            }
                        }
                    }
                }

                // Empty state only when both local and remote have settled with 0 shown results
                val totalShown = localArtists.size +
                    localTracks.size +
                    localAlbums.size +
                    matchingPlaylists.size +
                    onlineArtists.size +
                    onlineTracks.size +
                    onlineAlbums.size

                if (totalShown == 0 && !state.isSearching && !state.isSearchingRemote) {
                    item(key = "no_results") {
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                        ) {
                            Text(
                                text = stringResource(R.string.android_search_no_matches, state.searchQuery.trim()),
                                style = type.body,
                                color = colors.textSecondary,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(20.dp),
                            )
                        }
                    }
                }

                // Deep Catalog MusicBrainz Footer
                if (showCatalog && !state.isSearchingRemote && results != null) {
                    val isMusicBrainz = results.remoteProvider.equals("musicbrainz", ignoreCase = true)
                    item(key = "deep_catalog_footer") {
                        if (results.remoteFallbackUsed || isMusicBrainz) {
                            Text(
                                text = stringResource(R.string.android_search_deep_showing),
                                style = type.bodySm,
                                color = colors.textMuted,
                                textAlign = TextAlign.Center,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 8.dp),
                            )
                        } else {
                            Surface(
                                color = colors.surface,
                                shape = SoulbeetShapes.md,
                                border = BorderStroke(1.dp, colors.borderSubtle),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp)
                                    .clip(SoulbeetShapes.md)
                                    .clickable { onSearchDeepCatalog() },
                            ) {
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .padding(horizontal = 14.dp, vertical = 12.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.Center,
                                ) {
                                    Icon(
                                        imageVector = AppTab.SEARCH.tabIcon(),
                                        contentDescription = null,
                                        tint = colors.leafText,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Spacer(modifier = Modifier.width(8.dp))
                                    Text(
                                        text = stringResource(R.string.android_search_deep_cta),
                                        style = type.bodySm,
                                        color = colors.leafText,
                                        textAlign = TextAlign.Center,
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
internal fun RemoteArtwork(
    imageUrl: String?,
    fallbackTitle: String,
    size: Dp? = null,
    shape: Shape = SoulbeetShapes.xs,
    preferMusicIcon: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current
    val cleanUrl = imageUrl?.trim()?.takeIf { it.isNotEmpty() }
    val sizeMod = if (size != null) modifier.size(size) else modifier

    val placeholder: @Composable (Boolean) -> Unit = { drawBorder ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .clip(shape)
                .background(
                    Brush.linearGradient(
                        colors = listOf(colors.surfaceHigh, colors.surfaceLow),
                        start = Offset.Zero,
                        end = Offset(120f, 120f),
                    ),
                )
                .then(
                    if (drawBorder) Modifier.border(1.dp, colors.borderSubtle, shape) else Modifier,
                ),
            contentAlignment = Alignment.Center,
        ) {
            val initial = fallbackTitle.trim().firstOrNull()?.uppercaseChar()?.toString()
            if (!preferMusicIcon && initial != null) {
                Text(
                    text = initial,
                    style = if (size != null && size >= 96.dp) type.display else type.titleMd,
                    color = colors.textMuted,
                )
            } else {
                Icon(
                    imageVector = Icons.Filled.MusicNote,
                    contentDescription = null,
                    tint = colors.textMuted,
                    modifier = Modifier.size(
                        if (size != null) (size * 0.44f).coerceIn(16.dp, 38.dp) else 28.dp,
                    ),
                )
            }
        }
    }

    if (cleanUrl == null) {
        Box(modifier = sizeMod) { placeholder(true) }
    } else {
        SubcomposeAsyncImage(
            model = ImageRequest.Builder(context)
                .data(cleanUrl)
                .crossfade(true)
                .build(),
            contentDescription = fallbackTitle,
            contentScale = ContentScale.Crop,
            loading = { placeholder(false) },
            error = { placeholder(false) },
            modifier = sizeMod
                .clip(shape)
                .border(1.dp, colors.borderSubtle, shape),
        )
    }
}

@Composable
private fun RemoteArtistCard(
    artist: FfiOnlineArtistMatch,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val subtitle = formatFanCount(artist.fanCount)
        ?: artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() }

    Column(
        modifier = modifier
            .width(104.dp)
            .clip(SoulbeetShapes.md)
            .clickable(onClick = onClick)
            .padding(horizontal = 4.dp, vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        RemoteArtwork(
            imageUrl = artist.pictureUrl,
            fallbackTitle = artist.name,
            size = 76.dp,
            shape = SoulbeetShapes.full,
            preferMusicIcon = false,
        )
        Text(
            text = artist.name,
            style = type.bodySm,
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
        if (subtitle != null) {
            Text(
                text = subtitle,
                style = type.monoXs,
                color = colors.textMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textAlign = TextAlign.Center,
            )
        }
    }
}

@Composable
private fun RemoteAlbumCard(
    album: FfiOnlineAlbumMatch,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val year = formatReleaseYear(album.releaseDate)
    val trackCountLabel = album.trackCount?.takeIf { it > 0u }?.let { count ->
        pluralStringResource(R.plurals.android_plural_tracks, count.toInt(), count.toInt())
    }
    val metaLine = listOfNotNull(year, trackCountLabel).joinToString(" · ")

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier
            .clip(SoulbeetShapes.md)
            .clickable(onClick = onClick),
    ) {
        Column(
            modifier = Modifier.padding(10.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            RemoteArtwork(
                imageUrl = album.coverUrl,
                fallbackTitle = album.title,
                size = null,
                shape = SoulbeetShapes.sm,
                preferMusicIcon = true,
                modifier = Modifier
                    .fillMaxWidth()
                    .aspectRatio(1f),
            )
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = album.title,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = album.artist,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (metaLine.isNotEmpty()) {
                    Text(
                        text = metaLine,
                        style = type.monoXs,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
internal fun RemoteTrackRow(
    match: FfiOnlineTrackMatch,
    acquireState: TrackAcquireState?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    trackNumber: Int? = null,
    showCoverArt: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isInFlight = acquireState is TrackAcquireState.InFlight
    val isInLibrary = acquireState is TrackAcquireState.InLibrary
    val isManualChoice = acquireState is TrackAcquireState.NeedsManualChoice
    val failedMessage = (acquireState as? TrackAcquireState.Failed)?.message?.takeIf { it.isNotBlank() }

    val subtitle = buildString {
        append(match.artist)
        val albumName = match.album.trim()
        if (albumName.isNotEmpty()) {
            append(" · ")
            append(albumName)
        }
    }
    val variant = match.variantLabel?.trim()?.takeIf { it.isNotEmpty() }
    val durationText = match.durationSecs.toLong().takeIf { it > 0L }?.let {
        FormattingUtils.formatDurationSecs(it)
    }

    val pillBg = when (acquireState) {
        is TrackAcquireState.InFlight -> colors.accentSurface
        is TrackAcquireState.InLibrary -> colors.leafSurface
        is TrackAcquireState.NeedsManualChoice -> colors.goldSurface
        is TrackAcquireState.Failed -> colors.crimsonSurface
        null -> colors.surfaceHigh
    }
    val pillBorder = when (acquireState) {
        is TrackAcquireState.InFlight -> colors.accentText.copy(alpha = 0.45f)
        is TrackAcquireState.InLibrary -> colors.leafText.copy(alpha = 0.45f)
        is TrackAcquireState.NeedsManualChoice -> colors.gold.copy(alpha = 0.50f)
        is TrackAcquireState.Failed -> colors.crimsonText.copy(alpha = 0.45f)
        null -> colors.borderDefault
    }
    val pillContentColor = when (acquireState) {
        is TrackAcquireState.InFlight -> colors.accentText
        is TrackAcquireState.InLibrary -> colors.leafText
        is TrackAcquireState.NeedsManualChoice -> colors.gold
        is TrackAcquireState.Failed -> colors.crimsonText
        null -> colors.textPrimary
    }
    val pillLabel = when (acquireState) {
        is TrackAcquireState.InFlight -> acquireState.stageLabel
        is TrackAcquireState.InLibrary -> stringResource(R.string.android_common_in_library)
        is TrackAcquireState.NeedsManualChoice -> stringResource(R.string.android_search_pick_source)
        is TrackAcquireState.Failed -> stringResource(R.string.android_common_retry)
        null -> stringResource(R.string.android_search_acquire)
    }

    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 60.dp)
                .clip(SoulbeetShapes.sm)
                .clickable(enabled = !isInFlight, onClick = onClick)
                .alpha(if (acquireState != null) 1f else 0.9f)
                .padding(horizontal = 8.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (trackNumber != null) {
                TrackIndexCell(number = trackNumber)
                Spacer(modifier = Modifier.width(8.dp))
            }

            if (showCoverArt) {
                RemoteArtwork(
                    imageUrl = match.coverUrl,
                    fallbackTitle = match.title,
                    size = 44.dp,
                    shape = SoulbeetShapes.xs,
                    preferMusicIcon = true,
                )
                Spacer(modifier = Modifier.width(12.dp))
            }

            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = match.title,
                        style = type.body,
                        color = if (isInLibrary) colors.leafText else colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (variant != null) {
                        Surface(
                            color = colors.accentSurface,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
                        ) {
                            Text(
                                text = variant.uppercase(Locale.ROOT),
                                style = type.monoXs,
                                color = colors.accentText,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier
                                    .widthIn(max = 88.dp)
                                    .padding(horizontal = 6.dp, vertical = 1.dp),
                            )
                        }
                    }
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = subtitle,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (durationText != null) {
                        Text(
                            text = durationText,
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
                if (failedMessage != null) {
                    Text(
                        text = failedMessage,
                        style = type.bodySm,
                        color = colors.crimsonText,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            Spacer(modifier = Modifier.width(8.dp))

            Surface(
                modifier = Modifier.height(34.dp),
                color = pillBg,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, pillBorder),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    when (acquireState) {
                        is TrackAcquireState.InFlight -> CircularProgressIndicator(
                            color = colors.accentText,
                            strokeWidth = 1.8.dp,
                            modifier = Modifier.size(12.dp),
                        )
                        is TrackAcquireState.InLibrary -> Icon(
                            imageVector = Icons.Filled.PlayArrow,
                            contentDescription = null,
                            tint = colors.leafText,
                            modifier = Modifier.size(15.dp),
                        )
                        is TrackAcquireState.NeedsManualChoice -> Icon(
                            imageVector = Icons.Filled.Tune,
                            contentDescription = null,
                            tint = colors.gold,
                            modifier = Modifier.size(14.dp),
                        )
                        is TrackAcquireState.Failed -> Icon(
                            imageVector = Icons.Filled.Refresh,
                            contentDescription = null,
                            tint = colors.crimsonText,
                            modifier = Modifier.size(14.dp),
                        )
                        null -> Icon(
                            imageVector = Icons.Filled.CloudDownload,
                            contentDescription = null,
                            tint = colors.leafText,
                            modifier = Modifier.size(14.dp),
                        )
                    }
                    Text(
                        text = pillLabel,
                        style = type.monoXs,
                        color = pillContentColor,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.widthIn(max = 112.dp),
                    )
                }
            }
        }
        if (isInFlight) {
            SeamLightBar(active = true)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RemoteAlbumDetailSheet(
    detail: RemoteAlbumDetailUi,
    state: AppUiState,
    onDismiss: () -> Unit,
    onDismissNotice: () -> Unit = {},
    onBackToArtist: (() -> Unit)?,
    onOpenArtist: (FfiOnlineArtistMatch) -> Unit,
    onSearchArtist: ((String) -> Unit)? = null,
    onDownloadAlbum: () -> Unit,
    onAcquireTrack: (FfiOnlineTrackMatch) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val album = detail.album
    val metaLine = formatRemoteAlbumMeta(album)
    val albumDownloadState = state.effectiveAlbumDownloadState(album)
    val statusBannerMsg = when (albumDownloadState) {
        is AlbumDownloadState.Failed -> albumDownloadState.message
        else -> detail.downloadMessage
    }
    val statusBannerVisible = !statusBannerMsg.isNullOrBlank() && albumDownloadState !is AlbumDownloadState.InLibrary
    val statusBannerIsError = albumDownloadState is AlbumDownloadState.Failed || detail.downloadIsError

    val resolvedArtistId = album.artistId?.trim()?.takeIf { it.isNotEmpty() }
        ?: detail.tracks.firstOrNull { !it.artistId.isNullOrBlank() }?.artistId?.trim()
    val canOpenArtist = detail.returnToArtist != null ||
        resolvedArtistId != null ||
        (onSearchArtist != null && detail.album.artist.isNotBlank())

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .imePadding()
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                if (onBackToArtist != null && detail.returnToArtist != null) {
                    Row(
                        modifier = Modifier
                            .heightIn(min = 48.dp)
                            .clip(SoulbeetShapes.full)
                            .clickable(onClick = onBackToArtist)
                            .padding(end = 12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Icon(
                            imageVector = Icons.AutoMirrored.Filled.ArrowBack,
                            contentDescription = stringResource(R.string.android_search_back_to_artist_cd),
                            tint = colors.leafText,
                            modifier = Modifier.size(18.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_search_back_to_name, detail.returnToArtist.name),
                            style = type.bodySm,
                            color = colors.leafText,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    RemoteArtwork(
                        imageUrl = album.coverUrl,
                        fallbackTitle = album.title,
                        size = 84.dp,
                        shape = SoulbeetShapes.md,
                        preferMusicIcon = true,
                    )
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            text = album.title,
                            style = type.titleMd,
                            color = colors.textPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Row(
                            modifier = if (canOpenArtist) {
                                Modifier
                                    .heightIn(min = 36.dp)
                                    .clip(SoulbeetShapes.xs)
                                    .clickable {
                                        val backTarget = detail.returnToArtist
                                        val matchesBackTarget = backTarget != null && (
                                            (resolvedArtistId != null && backTarget.id == resolvedArtistId) ||
                                                (resolvedArtistId == null && (detail.album.artist.isBlank() || backTarget.name.equals(detail.album.artist.trim(), ignoreCase = true)))
                                            )
                                        if (matchesBackTarget && onBackToArtist != null) {
                                            onBackToArtist.invoke()
                                        } else if (resolvedArtistId != null) {
                                            onOpenArtist(
                                                FfiOnlineArtistMatch(
                                                    id = resolvedArtistId,
                                                    name = detail.album.artist,
                                                    disambiguation = null,
                                                    pictureUrl = null,
                                                    fanCount = null,
                                                    mbid = null,
                                                    provider = detail.album.provider,
                                                ),
                                            )
                                        } else if (onSearchArtist != null && detail.album.artist.isNotBlank()) {
                                            onSearchArtist(detail.album.artist)
                                        }
                                    }
                                    .padding(vertical = 2.dp)
                            } else {
                                Modifier
                            },
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                text = album.artist,
                                style = type.body,
                                color = if (canOpenArtist) colors.leafText else colors.textSecondary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                            if (canOpenArtist) {
                                Icon(
                                    imageVector = Icons.Filled.ChevronRight,
                                    contentDescription = stringResource(R.string.android_search_open_artist_cd),
                                    tint = colors.leafText,
                                    modifier = Modifier.size(16.dp),
                                )
                            }
                        }
                        if (metaLine.isNotEmpty()) {
                            Text(
                                text = metaLine,
                                style = type.monoXs,
                                color = colors.textMuted,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }

                // Prominent Download Album CTA + live download state feedback
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    val isInFlight = albumDownloadState is AlbumDownloadState.InFlight || detail.isDownloading
                    val ctaContainer = when {
                        isInFlight -> colors.accentSurface
                        albumDownloadState is AlbumDownloadState.InLibrary -> colors.leafSurface
                        albumDownloadState is AlbumDownloadState.NeedsManualChoice -> colors.goldSurface
                        albumDownloadState is AlbumDownloadState.Failed -> colors.crimsonSurface
                        else -> colors.leafSolid
                    }
                    val ctaContent = when {
                        isInFlight -> colors.accentText
                        albumDownloadState is AlbumDownloadState.InLibrary -> colors.leafText
                        albumDownloadState is AlbumDownloadState.NeedsManualChoice -> colors.gold
                        albumDownloadState is AlbumDownloadState.Failed -> colors.crimsonText
                        else -> colors.leafInk
                    }
                    val ctaBorder = when {
                        isInFlight -> BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f))
                        albumDownloadState is AlbumDownloadState.InLibrary -> BorderStroke(1.dp, colors.leafText.copy(alpha = 0.45f))
                        albumDownloadState is AlbumDownloadState.NeedsManualChoice -> BorderStroke(1.dp, colors.gold.copy(alpha = 0.50f))
                        albumDownloadState is AlbumDownloadState.Failed -> BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f))
                        else -> null
                    }
                    Button(
                        onClick = onDownloadAlbum,
                        enabled = !isInFlight,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = ctaContainer,
                            contentColor = ctaContent,
                            disabledContainerColor = colors.accentSurface,
                            disabledContentColor = colors.accentText,
                        ),
                        border = ctaBorder,
                        shape = SoulbeetShapes.full,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp),
                    ) {
                        when (albumDownloadState) {
                            is AlbumDownloadState.InFlight -> {
                                CircularProgressIndicator(
                                    color = colors.accentText,
                                    strokeWidth = 2.dp,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(modifier = Modifier.width(8.dp))
                                Text(
                                    text = albumDownloadState.stageLabel,
                                    style = type.body,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            is AlbumDownloadState.InLibrary -> {
                                Icon(
                                    imageVector = Icons.Filled.CheckCircle,
                                    contentDescription = null,
                                    modifier = Modifier.size(18.dp),
                                )
                                Spacer(modifier = Modifier.width(8.dp))
                                Text(
                                    text = stringResource(R.string.android_common_in_library),
                                    style = type.body,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            is AlbumDownloadState.NeedsManualChoice -> {
                                Icon(
                                    imageVector = Icons.Filled.Tune,
                                    contentDescription = null,
                                    modifier = Modifier.size(18.dp),
                                )
                                Spacer(modifier = Modifier.width(8.dp))
                                Text(
                                    text = stringResource(R.string.android_search_pick_source),
                                    style = type.body,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            is AlbumDownloadState.Failed -> {
                                Icon(
                                    imageVector = Icons.Filled.Refresh,
                                    contentDescription = null,
                                    modifier = Modifier.size(18.dp),
                                )
                                Spacer(modifier = Modifier.width(8.dp))
                                Text(
                                    text = stringResource(R.string.android_search_retry_download),
                                    style = type.body,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            null -> {
                                if (detail.isDownloading) {
                                    CircularProgressIndicator(
                                        color = colors.accentText,
                                        strokeWidth = 2.dp,
                                        modifier = Modifier.size(16.dp),
                                    )
                                    Spacer(modifier = Modifier.width(8.dp))
                                    Text(
                                        text = stringResource(R.string.android_common_starting),
                                        style = type.body,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                } else {
                                    Icon(
                                        imageVector = Icons.Filled.CloudDownload,
                                        contentDescription = null,
                                        modifier = Modifier.size(18.dp),
                                    )
                                    Spacer(modifier = Modifier.width(8.dp))
                                    Text(
                                        text = stringResource(R.string.android_search_download_album),
                                        style = type.body,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                        }
                    }

                    if (isInFlight) {
                        SeamLightBar(active = true)
                    }

                    if (statusBannerVisible) {
                        Surface(
                            color = if (statusBannerIsError) colors.crimsonSurface else colors.leafSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(
                                1.dp,
                                if (statusBannerIsError) {
                                    colors.crimsonText.copy(alpha = 0.4f)
                                } else {
                                    colors.leafText.copy(alpha = 0.4f)
                                },
                            ),
                        ) {
                            Text(
                                text = statusBannerMsg.orEmpty(),
                                style = type.bodySm,
                                color = if (statusBannerIsError) colors.crimsonText else colors.leafText,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                            )
                        }
                    }
                }

                HorizontalDivider(color = colors.borderSubtle)

                when {
                    detail.isLoading -> {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 24.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(modifier = Modifier.width(10.dp))
                            Text(
                                text = stringResource(R.string.android_search_loading_tracklist),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }

                    detail.error != null -> {
                        Surface(
                            color = colors.crimsonSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                        ) {
                            Text(
                                text = detail.error,
                                style = type.bodySm,
                                color = colors.crimsonText,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                            )
                        }
                    }

                    detail.tracks.isEmpty() -> {
                        Text(
                            text = stringResource(R.string.android_search_no_tracks_release),
                            style = type.bodySm,
                            color = colors.textMuted,
                            modifier = Modifier.padding(vertical = 12.dp),
                        )
                    }

                    else -> {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .weight(1f, fill = false)
                                .heightIn(max = 380.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            itemsIndexed(
                                detail.tracks,
                                key = { idx, tr -> "rad_${idx}_${acquireTrackKey(tr)}" },
                            ) { idx, track ->
                                RemoteTrackRow(
                                    match = track,
                                    acquireState = state.effectiveTrackAcquireState(track),
                                    onClick = { onAcquireTrack(track) },
                                    trackNumber = idx + 1,
                                    showCoverArt = false,
                                )
                            }
                        }
                    }
                }
            }

            val visibleNotice = state.notice?.takeUnless { n ->
                statusBannerVisible && n.message.trim() == statusBannerMsg?.trim()
            }
            SheetNoticeBanner(
                notice = visibleNotice,
                onDismiss = onDismissNotice,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .navigationBarsPadding()
                    .imePadding(),
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun RemoteArtistDetailSheet(
    detail: RemoteArtistDetailUi,
    state: AppUiState,
    onDismiss: () -> Unit,
    onDismissNotice: () -> Unit = {},
    onSelectDisambiguationArtist: (FfiOnlineArtistMatch) -> Unit,
    onAcquireTrack: (FfiOnlineTrackMatch) -> Unit,
    onOpenAlbum: (FfiOnlineAlbumMatch) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val artist = detail.detail?.artist ?: detail.artist
    val loaded = detail.detail
    val subtitle = listOfNotNull(
        artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() },
        formatFanCount(artist.fanCount),
    ).joinToString(" · ")
    val providerLabel = (loaded?.provider ?: artist.provider).trim()

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .imePadding()
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    RemoteArtwork(
                        imageUrl = artist.pictureUrl,
                        fallbackTitle = artist.name,
                        size = 72.dp,
                        shape = SoulbeetShapes.full,
                        preferMusicIcon = false,
                    )
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(4.dp),
                    ) {
                        Text(
                            text = artist.name,
                            style = type.titleMd,
                            color = colors.textPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        if (subtitle.isNotEmpty()) {
                            Text(
                                text = subtitle,
                                style = type.bodySm,
                                color = colors.textSecondary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        if (providerLabel.isNotEmpty()) {
                            Surface(
                                color = colors.surfaceHigh,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.borderSubtle),
                            ) {
                                Text(
                                    text = providerLabel.uppercase(Locale.ROOT),
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                )
                            }
                        }
                    }
                }

                HorizontalDivider(color = colors.borderSubtle)

                when {
                    detail.isLoading -> {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 24.dp),
                            horizontalArrangement = Arrangement.Center,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(modifier = Modifier.width(10.dp))
                            Text(
                                text = stringResource(R.string.android_search_loading_artist),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }

                    detail.error != null -> {
                        Surface(
                            color = colors.crimsonSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                        ) {
                            Text(
                                text = detail.error,
                                style = type.bodySm,
                                color = colors.crimsonText,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(14.dp),
                            )
                        }
                    }

                    loaded != null -> {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .weight(1f, fill = false)
                                .heightIn(max = 500.dp),
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            if (loaded.others.isNotEmpty()) {
                                item(key = "artist_disambiguation") {
                                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                        Text(
                                            text = stringResource(R.string.android_search_other_artists_upper),
                                            style = type.monoXs,
                                            color = colors.textMuted,
                                        )
                                        LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                            itemsIndexed(
                                                loaded.others,
                                                key = { idx, other -> "oth_${idx}_${other.id}" },
                                            ) { _, other ->
                                                val label = buildString {
                                                    append(other.name)
                                                    other.disambiguation?.trim()?.takeIf { it.isNotEmpty() }?.let { d ->
                                                        append(" (")
                                                        append(d)
                                                        append(")")
                                                    }
                                                }
                                                OutlinedButton(
                                                    onClick = { onSelectDisambiguationArtist(other) },
                                                    shape = SoulbeetShapes.full,
                                                    border = BorderStroke(1.dp, colors.borderDefault),
                                                    modifier = Modifier.heightIn(min = 48.dp),
                                                ) {
                                                    Text(
                                                        text = label,
                                                        style = type.bodySm,
                                                        color = colors.textPrimary,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            if (loaded.topTracks.isNotEmpty()) {
                                item(key = "artist_top_tracks_header") {
                                    Text(
                                        text = stringResource(R.string.android_search_top_tracks),
                                        style = type.titleMd,
                                        color = colors.textPrimary,
                                    )
                                }
                                itemsIndexed(
                                    loaded.topTracks,
                                    key = { idx, tr -> "att_${idx}_${acquireTrackKey(tr)}" },
                                ) { _, track ->
                                    RemoteTrackRow(
                                        match = track,
                                        acquireState = state.effectiveTrackAcquireState(track),
                                        onClick = { onAcquireTrack(track) },
                                    )
                                }
                            }

                        if (loaded.albums.isNotEmpty()) {
                            item(key = "artist_albums_header") {
                                Text(
                                    text = stringResource(R.string.android_search_discography),
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                )
                            }
                            itemsIndexed(
                                loaded.albums,
                                key = { idx, al -> "aal_${idx}_${al.id}" },
                            ) { _, album ->
                                val albumMeta = formatRemoteAlbumMeta(album)
                                Row(
                                    modifier = Modifier
                                        .fillMaxWidth()
                                        .heightIn(min = 60.dp)
                                        .clip(SoulbeetShapes.sm)
                                        .clickable { onOpenAlbum(album) }
                                        .padding(horizontal = 8.dp, vertical = 6.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    RemoteArtwork(
                                        imageUrl = album.coverUrl,
                                        fallbackTitle = album.title,
                                        size = 48.dp,
                                        shape = SoulbeetShapes.xs,
                                        preferMusicIcon = true,
                                    )
                                    Spacer(modifier = Modifier.width(12.dp))
                                    Column(
                                        modifier = Modifier.weight(1f),
                                        verticalArrangement = Arrangement.spacedBy(2.dp),
                                    ) {
                                        Text(
                                            text = album.title,
                                            style = type.body,
                                            color = colors.textPrimary,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (albumMeta.isNotEmpty()) {
                                            Text(
                                                text = albumMeta,
                                                style = type.monoXs,
                                                color = colors.textMuted,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                    Icon(
                                        imageVector = Icons.Filled.ChevronRight,
                                        contentDescription = stringResource(R.string.android_search_open_album_cd),
                                        tint = colors.textMuted,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                        }

                        if (loaded.topTracks.isEmpty() && loaded.albums.isEmpty()) {
                            item(key = "artist_empty_catalog") {
                                Text(
                                    text = stringResource(R.string.android_search_artist_empty),
                                    style = type.bodySm,
                                    color = colors.textMuted,
                                    modifier = Modifier.padding(vertical = 8.dp),
                                )
                            }
                        }
                    }
                }
            }
            }

            SheetNoticeBanner(
                notice = state.notice,
                onDismiss = onDismissNotice,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .navigationBarsPadding()
                    .imePadding(),
            )
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ManualSourcePickerSheet(
    picker: ManualSourcePickerUiState,
    notice: UiNotice? = null,
    onDismissNotice: () -> Unit = {},
    onDismiss: () -> Unit,
    onSelectGroup: (ManualSourceGroupUi) -> Unit,
    onRetrySearch: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val hasBottomRetryCta = !picker.isLoadingSources && picker.selectableGroups.isEmpty()

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .imePadding()
                    .padding(horizontal = 16.dp)
                    .padding(bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Text(
                            text = stringResource(R.string.android_search_pick_a_source),
                            style = type.titleMd,
                            color = colors.textPrimary,
                            modifier = Modifier.weight(1f),
                        )
                        if (!picker.isLoadingSources && picker.selectableGroups.isNotEmpty() && picker.error == null) {
                            TextButton(
                                onClick = onRetrySearch,
                                enabled = !picker.isSubmitting,
                            ) {
                                Text(
                                    text = stringResource(R.string.android_search_search_again),
                                    style = type.bodySm,
                                    color = colors.leafText,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                    Text(
                        text = buildString {
                            append(picker.title)
                            if (picker.artist.isNotBlank()) {
                                append(" · ")
                                append(picker.artist)
                            }
                        },
                        style = type.body,
                        color = colors.textSecondary,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (picker.reasonMessage.isNotBlank()) {
                        Text(
                            text = picker.reasonMessage,
                            style = type.bodySm,
                            color = colors.textMuted,
                        )
                    }
                }

                if (picker.error != null) {
                    Surface(
                        color = colors.crimsonSurface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.4f)),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 12.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Text(
                                text = picker.error,
                                style = type.bodySm,
                                color = colors.crimsonText,
                                modifier = Modifier.weight(1f),
                            )
                            if (!hasBottomRetryCta) {
                                TextButton(
                                    onClick = onRetrySearch,
                                    enabled = !picker.isLoadingSources && !picker.isSubmitting,
                                ) {
                                    Text(stringResource(R.string.android_search_search_again), style = type.bodySm, color = colors.crimsonText)
                                }
                            }
                        }
                    }
                }

                if (picker.isLoadingSources) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(18.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_search_finding_sources),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                HorizontalDivider(color = colors.borderSubtle)

                when {
                    picker.selectableGroups.isNotEmpty() -> {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .weight(1f, fill = false)
                                .heightIn(max = 400.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            itemsIndexed(
                                picker.selectableGroups,
                                key = { idx, g -> "msp_${idx}_${g.source}_${g.groupId}" },
                            ) { _, group ->
                                ManualSourceGroupCard(
                                    group = group,
                                    fallbackTitle = picker.title,
                                    isSubmitting = picker.isSubmitting,
                                    onSelect = { onSelectGroup(group) },
                                )
                            }
                        }
                    }

                    !picker.isLoadingSources && picker.previewCandidates.isNotEmpty() -> {
                        Text(
                            text = stringResource(R.string.android_search_previous_matches_upper),
                            style = type.monoXs,
                            color = colors.textMuted,
                        )
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .weight(1f, fill = false)
                                .heightIn(max = 320.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            itemsIndexed(
                                picker.previewCandidates,
                                key = { idx, c -> "mspc_${idx}_${c.source}_${c.groupId}" },
                            ) { _, cand ->
                                val trackCountText = formatSourceTrackCount(
                                    itemCount = cand.itemCount.toInt(),
                                    expectedCount = cand.expectedCount?.toInt(),
                                )
                                val sizeText = formatSourceSize(cand.totalSize.toLong())
                                val friendlySource = formatFriendlySourceLabel(cand.source, cand.backend)
                                val meta = listOfNotNull(
                                    normalizeQualityBadge(cand.quality),
                                    trackCountText,
                                    sizeText,
                                    friendlySource,
                                ).joinToString(" · ")
                                Surface(
                                    color = colors.surface,
                                    shape = SoulbeetShapes.md,
                                    border = BorderStroke(1.dp, colors.borderSubtle),
                                    modifier = Modifier.alpha(0.75f),
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(12.dp),
                                        verticalArrangement = Arrangement.spacedBy(3.dp),
                                    ) {
                                        Text(
                                            text = cand.title.ifBlank { picker.title },
                                            style = type.body,
                                            color = colors.textPrimary,
                                            maxLines = 2,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                        if (meta.isNotEmpty()) {
                                            Text(
                                                text = meta,
                                                style = type.monoXs,
                                                color = colors.textMuted,
                                                maxLines = 2,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                        OutlinedButton(
                            onClick = onRetrySearch,
                            enabled = !picker.isSubmitting,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 44.dp),
                        ) {
                            Text(stringResource(R.string.android_search_search_sources_again), style = type.body, color = colors.textPrimary)
                        }
                    }

                    !picker.isLoadingSources -> {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 16.dp),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.android_search_no_sources),
                                style = type.bodySm,
                                color = colors.textMuted,
                                textAlign = TextAlign.Center,
                            )
                            OutlinedButton(
                                onClick = onRetrySearch,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.borderDefault),
                                modifier = Modifier.heightIn(min = 44.dp),
                            ) {
                                Text(stringResource(R.string.android_search_search_sources_again), style = type.bodySm, color = colors.textPrimary)
                            }
                        }
                    }
                }
            }

            val visibleNotice = notice?.takeUnless { n ->
                !picker.error.isNullOrBlank() && n.message.trim() == picker.error.trim()
            }
            SheetNoticeBanner(
                notice = visibleNotice,
                onDismiss = onDismissNotice,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .navigationBarsPadding()
                    .imePadding(),
            )
        }
    }
}

@Composable
private fun ManualSourceGroupCard(
    group: ManualSourceGroupUi,
    fallbackTitle: String,
    isSubmitting: Boolean,
    onSelect: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val displayTitle = group.title.trim().ifBlank { fallbackTitle }
    val trackCountText = formatSourceTrackCount(group.itemCount, group.expectedCount)
    val sizeText = formatSourceSize(group.totalSize)
    val friendlySource = formatFriendlySourceLabel(group.source, group.backend)
    val sourceMeta = listOfNotNull(
        group.artist?.trim()?.takeIf { it.isNotEmpty() },
        trackCountText,
        sizeText,
        friendlySource,
    ).joinToString(" · ")
    val qualityBadge = normalizeQualityBadge(group.quality)
    val lossless = qualityBadge != null && isLosslessQuality(qualityBadge)

    Surface(
        onClick = onSelect,
        enabled = !isSubmitting,
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 68.dp)
                .padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                Text(
                    text = displayTitle,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    if (qualityBadge != null) {
                        Surface(
                            color = if (lossless) colors.leafSurface else colors.surfaceHigh,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(
                                1.dp,
                                if (lossless) colors.leafText.copy(alpha = 0.35f) else colors.borderDefault,
                            ),
                        ) {
                            Text(
                                text = qualityBadge,
                                style = type.monoXs,
                                color = if (lossless) colors.leafText else colors.textSecondary,
                                maxLines = 1,
                                softWrap = false,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier
                                    .widthIn(max = 96.dp)
                                    .padding(horizontal = 6.dp, vertical = 2.dp),
                            )
                        }
                    }
                    if (sourceMeta.isNotEmpty()) {
                        Text(
                            text = sourceMeta,
                            style = type.bodySm,
                            color = colors.textSecondary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                    }
                }
            }

            Surface(
                modifier = Modifier.height(36.dp),
                color = colors.leafSolid,
                shape = SoulbeetShapes.full,
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    if (isSubmitting) {
                        CircularProgressIndicator(
                            color = colors.leafInk,
                            strokeWidth = 1.8.dp,
                            modifier = Modifier.size(13.dp),
                        )
                    } else {
                        Icon(
                            imageVector = Icons.Filled.CloudDownload,
                            contentDescription = null,
                            tint = colors.leafInk,
                            modifier = Modifier.size(14.dp),
                        )
                    }
                    Text(
                        text = stringResource(R.string.android_common_get),
                        style = type.bodySm,
                        color = colors.leafInk,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
    }
}

internal fun formatFriendlySourceLabel(source: String, backend: String?): String? {
    val trimmed = source.trim()
    val normBackend = backend?.trim()?.lowercase(Locale.ROOT).orEmpty()
    return when {
        trimmed.startsWith("ytm:", ignoreCase = true) || normBackend == "ytdlp" -> "YouTube Music"
        normBackend == "archive" || trimmed.startsWith("archive:", ignoreCase = true) -> "Internet Archive"
        normBackend == "gdstudio" || trimmed.startsWith("gdstudio:", ignoreCase = true) -> "NetEase"
        normBackend == "airdcpp" || trimmed.startsWith("airdcpp:", ignoreCase = true) -> "DC++"
        trimmed.isEmpty() -> null
        else -> trimmed
            .removePrefix("slskd:")
            .removePrefix("soulseek:")
            .trim()
            .take(32)
            .takeIf { it.isNotEmpty() }
    }
}

internal fun normalizeQualityBadge(raw: String): String? {
    val normalized = raw.trim().uppercase(Locale.ROOT)
    return normalized.takeIf { it.isNotEmpty() && it != "UNKNOWN" && it != "N/A" }
}

internal fun isLosslessQuality(normalizedQuality: String): Boolean {
    val upper = normalizedQuality.uppercase(Locale.ROOT)
    return "FLAC" in upper ||
        "ALAC" in upper ||
        "WAV" in upper ||
        "APE" in upper ||
        "AIFF" in upper ||
        "DSD" in upper ||
        "LOSSLESS" in upper
}

@Composable
private fun formatSourceTrackCount(itemCount: Int, expectedCount: Int?): String? {
    if (itemCount <= 0) return null
    return when {
        expectedCount != null && expectedCount > 1 -> stringResource(
            R.string.android_search_tracks_of_expected,
            itemCount.toString(),
            expectedCount.toString(),
        )
        else -> pluralStringResource(R.plurals.android_plural_tracks, itemCount, itemCount)
    }
}

private fun formatSourceSize(bytes: Long): String? {
    if (bytes <= 0L) return null
    val mb = bytes.toDouble() / (1024.0 * 1024.0)
    return if (mb >= 1024.0) {
        String.format(Locale.getDefault(), "%.1f GB", mb / 1024.0)
    } else if (mb >= 1.0) {
        String.format(Locale.getDefault(), "%.0f MB", mb)
    } else {
        val kb = (bytes / 1024L).coerceAtLeast(1L)
        "$kb KB"
    }
}
