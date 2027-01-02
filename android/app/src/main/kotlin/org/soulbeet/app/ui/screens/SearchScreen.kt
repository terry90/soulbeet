package org.soulbeet.app.ui.screens

import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.material3.LocalTextStyle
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
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyItemScope
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.History
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.SubcomposeAsyncImage
import coil.request.ImageRequest
import org.soulbeet.app.AppUiState
import org.soulbeet.app.CatalogBlock
import org.soulbeet.app.CatalogCard
import org.soulbeet.app.CatalogStates
import org.soulbeet.app.arrangedBelow
import org.soulbeet.app.catalogRowsOf
import org.soulbeet.app.goOnWith
import org.soulbeet.app.kind
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.MUSICBRAINZ
import org.soulbeet.app.MUSIC_RESULTS
import org.soulbeet.app.R
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.holdsSong
import org.soulbeet.app.playsAlbum
import org.soulbeet.app.playsMix
import org.soulbeet.app.playsSong
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ClipView
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.CatalogNotice
import org.soulbeet.app.ui.components.CatalogNoticeActions
import org.soulbeet.app.ui.components.CatalogPress
import org.soulbeet.app.ui.components.MissedLine
import org.soulbeet.app.ui.components.PlaylistArtwork
import org.soulbeet.app.ui.components.SongGap
import org.soulbeet.app.ui.components.SongHeight
import org.soulbeet.app.ui.components.SongReach
import org.soulbeet.app.ui.components.SpokenEnd
import org.soulbeet.app.ui.components.TextTabs
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.app.ui.components.WidePage
import org.soulbeet.app.ui.components.catalogSpoken
import org.soulbeet.app.ui.components.gapWords
import org.soulbeet.app.ui.components.letsGoOfFocus
import org.soulbeet.app.ui.components.LoadingSongRow
import org.soulbeet.app.ui.components.PlaySlot
import org.soulbeet.app.ui.components.offers
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.components.rememberClipView
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.components.saidOnce
import org.soulbeet.app.ui.components.songRow
import org.soulbeet.app.ui.components.tabListPadding
import org.soulbeet.app.ui.localizedLabel
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiCatalogGap
import org.soulbeet.core.FfiCatalogSection
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiTrack

/** Where the page of the [words] stands, also while it is out of sight. Other words begin at the top. */
@Composable
internal fun rememberSearchList(words: String): LazyListState =
    rememberSaveable(words.trim(), saver = LazyListState.Saver) { LazyListState() }

/** What a search looks through, and what it found. The field for it is in [SearchTopBar]. */
@OptIn(ExperimentalLayoutApi::class, ExperimentalFoundationApi::class)
@Composable
internal fun SearchScreen(
    state: AppUiState,
    artAuthority: String,
    bottomContentPadding: PaddingValues,
    onSubmitQuery: (String) -> Unit,
    onClearRecents: () -> Unit,
    onSelectFilter: (SearchFilter) -> Unit,
    onPlayTrack: (FfiTrack) -> Unit,
    /** The Play button of a song in the library, which also pauses it. */
    onPressTrack: (FfiTrack) -> Unit,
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
    catalog: CatalogActions,
    onSearchDeepCatalog: () -> Unit,
    noticeActions: CatalogNoticeActions,
    onOpenMix: (ContextualMixUi) -> Unit = {},
    onPlayMix: (ContextualMixUi) -> Unit = {},
    /** Whether the field above has the focus. */
    isTyping: () -> Boolean = { false },
    /** Outlives the page, which is where it was after Sources. */
    list: LazyListState = rememberSearchList(state.searchQuery),
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val focusManager = LocalFocusManager.current
    val query = state.searchQuery.trim()
    val results = state.searchResults?.takeIf { it.answers(query) }
    val states = rememberCatalogStates(state)

    val library = foundInLibrary(state, results)
    val catalogFound = foundInCatalog(state, results, library, states)
    // Held back until the library has answered, so that the card never moves.
    val waitsForLibrary = state.isSearching || results == null && state.catalog.ask == null
    val isAsking = state.catalog.isRunning || waitsForLibrary
    val card = state.catalog.card(state.searchFilter, hasRows = catalogFound.rows > 0)
        .takeUnless { waitsForLibrary || state.config.offlineOnly }
    val gap = state.catalog.gap(state.searchFilter).takeIf { catalogFound.rows > 0 }
    val offersMusicBrainz = catalogFound.rows > 0 && card == null && (!isAsking || gap != null) &&
        !catalogFound.provider.equals(MUSICBRAINZ, ignoreCase = true)
    val catalogHeading = remember { FocusRequester() }
    val cardTitle = remember { FocusRequester() }
    // The words and the button that was pressed for them.
    var pressed by remember { mutableStateOf<Pair<String, CatalogPress>?>(null) }
    val letGo = letsGoOfFocus()
    val note = { press: CatalogPress ->
        letGo()
        pressed = query to press
    }
    LaunchedEffect(state.catalog, state.searchFilter, query, isAsking) {
        val (words, press) = pressed ?: return@LaunchedEffect
        // What a later part of the answer adds is below, and moves the focus no more.
        if (words != query || !isAsking || state.catalog.isPartlyThere) pressed = null
        val isThere = when (press) {
            CatalogPress.MISSED_LINE -> gap != null
            CatalogPress.MUSICBRAINZ_LINE -> offersMusicBrainz
            else -> card?.offers(press) == true
        }
        if (words != query || isThere) return@LaunchedEffect
        withFrameNanos {}
        if (isTyping()) return@LaunchedEffect
        if (card != null) {
            cardTitle.requestFocusIfPresent()
        } else if (!catalogHeading.requestFocusIfPresent()) {
            // Below a long library it is out of sight.
            val below = catalogFound.items + listOf(gap != null, offersMusicBrainz).count { it }
            val info = list.layoutInfo
            val tabs = info.visibleItemsInfo.find { it.key == "tabs" }?.size ?: 0
            list.scrollToItem((info.totalItemsCount - below - 1).coerceAtLeast(0), -tabs)
            withFrameNanos {}
            catalogHeading.requestFocusIfPresent()
        }
    }

    val songs = remember(results, state.catalog, state.searchFilter, states) {
        val rows = catalogFound.blocks.filterIsInstance<FoundRows.Songs>().flatMap { it.rows }
        states.clipKeys(rows, ::foundSongRow)
    }
    val asked = state.catalog.ask?.query
    val clips = rememberClipView(
        view = MUSIC_RESULTS,
        words = asked,
        isSettled = state.catalog.tabs != null && !state.catalog.isWaiting && asked == query,
        songs = songs,
        list = list,
    )

    BoxWithConstraints(modifier = modifier.fillMaxSize()) {
        val spoken = catalogSpoken(
            isWaiting = query.isEmpty() || state.config.offlineOnly || isAsking,
            end = card?.end,
            gap = gap,
            found = catalogFound.rows,
            tab = state.searchFilter,
        ).takeIf { card != null || state.catalog.tabs != null }
        SpokenEnd(saidOnce(state.catalog to state.searchFilter, spoken))
        // Keep room for the tabs and a complete result above the player.
        val pinTabs = maxHeight - bottomContentPadding.calculateBottomPadding() >= 200.dp
        val wide = maxWidth >= WidePage
        val tabs: @Composable LazyItemScope.() -> Unit = {
            TextTabs(
                tabs = SearchFilter.entries.map { it to it.localizedLabel() },
                selected = state.searchFilter,
                onSelect = onSelectFilter,
                modifier = Modifier
                    .reachesOver(start = 16.dp, end = 16.dp)
                    .background(colors.canvas),
            )
        }

        LazyColumn(
            state = list,
            modifier = Modifier.fillMaxSize(),
            contentPadding = bottomContentPadding.tabListPadding(top = 0.dp),
            verticalArrangement = Arrangement.spacedBy(SongGap),
        ) {
            if (pinTabs) stickyHeader(key = "tabs", content = tabs) else item(key = "tabs", content = tabs)
            if (query.isEmpty()) {
                if (state.config.recentSearches.isNotEmpty()) {
                    item(key = "recent_searches") {
                        Column(
                            modifier = Modifier.padding(top = 4.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = stringResource(R.string.android_search_recent),
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                    modifier = Modifier.semantics { heading() },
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

                val mixes = searchMixes(state.contextualMixes)
                if (mixes.isNotEmpty()) {
                    item(key = "your_mixes") {
                        Box(Modifier.partHeading(first = state.config.recentSearches.isEmpty())) {
                            SearchMixes(
                                mixes = mixes,
                                onOpenMix = { mix ->
                                    focusManager.clearFocus()
                                    onOpenMix(mix)
                                },
                                onPlayMix = { mix ->
                                    focusManager.clearFocus()
                                    onPlayMix(mix)
                                },
                                isPlaying = state::playsMix,
                            )
                        }
                    }
                }
            } else {
                val showsLibrary = library.kinds > 0 || state.config.offlineOnly
                if (showsLibrary) {
                    libraryResults(
                        found = library,
                        state = state,
                        artAuthority = artAuthority,
                        nothing = if (state.isSearching) null else query,
                        onOpenAlbum = onOpenAlbum,
                        onOpenArtist = onOpenArtist,
                        onOpenPlaylist = onOpenPlaylist,
                    ) { track ->
                        val isLoaded = state.holdsSong(track.id)
                        val isCached = track.id in state.offlineTrackIds
                        TrackRow(
                            title = track.title,
                            artist = track.artistName,
                            durationSecs = track.durationSecs.takeIf { wide },
                            coverArtId = track.coverArtId,
                            artAuthority = artAuthority,
                            modifier = Modifier.songRow(SongGap, last = false),
                            isPlaying = isLoaded,
                            isOfflineCached = isCached,
                            isUnavailableOffline = state.config.offlineOnly && !isCached,
                            song = DecisionSong.of(track),
                            userRating = track.userRating.toInt(),
                            onClick = { onPlayTrack(track) },
                            onAddToPlaylistClick = { onAddToPlaylist(track) },
                            onShareClick = if (!track.isDiscovery) ({ onShareTrack(track) }) else null,
                            onPlayNextClick = onPlayNextTrack?.let { cb -> { cb(track) } },
                            onAddToQueueClick = onAddTrackToQueue?.let { cb -> { cb(track) } },
                            onStartRadioClick = onStartTrackRadio?.let { cb -> { cb(track) } },
                            onSoundProfileClick = onSoundProfileTrack?.let { cb -> { cb(track) } },
                            onGoToAlbumClick = if (onGoToTrackAlbum != null && !track.albumId.isNullOrBlank()) ({ onGoToTrackAlbum(track) }) else null,
                            onGoToArtistClick = if (onGoToTrackArtist != null && !track.artistId.isNullOrBlank()) ({ onGoToTrackArtist(track) }) else null,
                            playSlot = PlaySlot(state.playsSong(track.id)) { onPressTrack(track) },
                        )
                    }
                }
                if (!state.config.offlineOnly) {
                    catalogResults(
                        found = catalogFound,
                        isAsking = isAsking,
                        card = card,
                        gap = gap,
                        offersMusicBrainz = offersMusicBrainz,
                        state = state,
                        states = states,
                        actions = catalog,
                        clips = clips,
                        wide = wide,
                        first = !showsLibrary,
                        heading = catalogHeading,
                        cardTitle = cardTitle,
                        onSearchMusicBrainz = {
                            note(CatalogPress.MUSICBRAINZ_LINE)
                            onSearchDeepCatalog()
                        },
                        onMissedAgain = {
                            note(CatalogPress.MISSED_LINE)
                            noticeActions.onTryAgain()
                        },
                        noticeActions = noticeActions.pressing(note),
                    )
                }
            }
        }
    }
}

/** What was found stays while a word is still being typed, until the next answer. */
private fun FfiSearchResults.answers(asked: String): Boolean {
    val answered = query.trim()
    return asked.isNotEmpty() && answered.isNotEmpty() &&
        (asked.startsWith(answered, ignoreCase = true) || answered.startsWith(asked, ignoreCase = true))
}

/** The part of the library that is shown under the chosen tab. */
private class LibraryFound(
    val artists: List<FfiArtist>,
    val tracks: List<FfiTrack>,
    val albums: List<FfiAlbum>,
    val playlists: List<FfiPlaylist>,
) {
    val kinds = listOf(artists, tracks, albums, playlists).count { it.isNotEmpty() }
}

private fun foundInLibrary(state: AppUiState, results: FfiSearchResults?): LibraryFound {
    val filter = state.searchFilter
    val all = filter == SearchFilter.ALL
    fun <T> List<T>?.shown(tab: SearchFilter, alone: Int, among: Int) = when {
        filter == tab -> orEmpty().take(alone)
        all -> orEmpty().take(among)
        else -> emptyList()
    }
    return LibraryFound(
        artists = results?.localArtists.shown(SearchFilter.ARTISTS, alone = 25, among = 6),
        tracks = results?.localTracks.shown(SearchFilter.TRACKS, alone = 30, among = 10),
        albums = results?.localAlbums.shown(SearchFilter.ALBUMS, alone = 25, among = 6),
        playlists = if (all) {
            state.playlists.filter { it.name.contains(state.searchQuery.trim(), ignoreCase = true) }.take(8)
        } else {
            emptyList()
        },
    )
}

/** The first part starts 20 below the tabs, the next one 24 below the last row. */
private fun Modifier.partHeading(first: Boolean) = padding(top = if (first) 16.dp else 20.dp)

private fun LazyListScope.libraryResults(
    found: LibraryFound,
    state: AppUiState,
    artAuthority: String,
    nothing: String?,
    onOpenAlbum: (FfiAlbum) -> Unit,
    onOpenArtist: (FfiArtist) -> Unit,
    onOpenPlaylist: (FfiPlaylist) -> Unit,
    song: @Composable (FfiTrack) -> Unit,
) {
    val named = found.kinds > 1
    fun heading(key: String, words: Int) {
        if (named) item(key = key) { CatalogSubheading(stringResource(words)) }
    }
    item(key = "library") {
        SearchHeading(
            title = stringResource(R.string.search_in_your_library),
            note = if (state.config.offlineOnly) stringResource(R.string.modal_offline_only) else null,
            modifier = Modifier
                .partHeading(first = true)
                .padding(bottom = if (named || found.kinds == 0) 0.dp else 8.dp),
        )
    }
    if (found.kinds == 0 && nothing != null) {
        item(key = "library_nothing") { SearchNote(stringResource(R.string.android_search_no_matches, nothing)) }
    }
    if (found.artists.isNotEmpty()) {
        heading("library_artists", R.string.android_library_cat_artists)
        items(found.artists, key = { "ar_${it.id}" }) { artist ->
            val albums = artist.albumCount.toInt()
            LibraryRow(
                name = artist.name,
                line = pluralStringResource(R.plurals.android_plural_albums, albums, albums),
                onClick = { onOpenArtist(artist) },
            ) {
                TrackArtwork(
                    coverArtId = artist.coverArtId,
                    artAuthority = artAuthority,
                    fallbackTitle = artist.name,
                    size = 44.dp,
                    shape = SoulbeetShapes.full,
                    fallbackKind = ArtworkFallbackKind.ARTIST,
                )
            }
        }
    }
    if (found.tracks.isNotEmpty()) {
        heading("library_tracks", R.string.android_library_cat_tracks)
        items(found.tracks, key = { "lt_${it.id}" }) { song(it) }
    }
    if (found.albums.isNotEmpty()) {
        heading("library_albums", R.string.android_library_cat_albums)
        items(found.albums, key = { "al_${it.id}" }) { album ->
            LibraryRow(
                name = album.name,
                line = listOfNotNull(album.artistName, album.year?.toString()).joinToString(" · "),
                onClick = { onOpenAlbum(album) },
            ) {
                TrackArtwork(
                    coverArtId = album.coverArtId,
                    artAuthority = artAuthority,
                    fallbackTitle = album.name,
                    size = 44.dp,
                    shape = SoulbeetShapes.sm,
                    fallbackKind = ArtworkFallbackKind.ALBUM,
                )
            }
        }
    }
    if (found.playlists.isNotEmpty()) {
        heading("library_playlists", R.string.android_library_cat_playlists)
        items(found.playlists, key = { "pl_${it.id}" }) { playlist ->
            val songs = playlist.songCount.toInt()
            LibraryRow(
                name = playlist.name,
                line = pluralStringResource(R.plurals.android_plural_tracks, songs, songs),
                onClick = { onOpenPlaylist(playlist) },
            ) {
                PlaylistArtwork(
                    name = playlist.name,
                    coverArtId = playlist.coverArtId,
                    artAuthority = artAuthority,
                    size = 44.dp,
                    slug = playlist.slug,
                    kind = playlist.kind,
                    shape = SoulbeetShapes.sm,
                )
            }
        }
    }
}

/** Something of the library that opens a page of its own. */
@Composable
private fun LibraryRow(name: String, line: String, onClick: () -> Unit, artwork: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        modifier = Modifier
            .songRow(SongGap, last = false)
            .fillMaxWidth()
            .heightIn(min = SongHeight)
            .clip(SoulbeetShapes.sm)
            .clickable(onClick = onClick)
            .padding(horizontal = SongReach, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        artwork()
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(
                text = name,
                style = type.body,
                color = colors.textPrimary,
            )
            Text(
                text = line,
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
            modifier = Modifier.padding(start = 8.dp).size(20.dp),
        )
    }
}

/** Rows of one kind that stand together, each with its place among all of that kind. */
private sealed interface FoundRows {
    val kind: FfiCatalogSection
    val size: Int

    class Artists(val rows: List<IndexedValue<FfiOnlineArtistMatch>>) : FoundRows {
        override val kind get() = FfiCatalogSection.ARTISTS
        override val size get() = rows.size
    }

    class Songs(val rows: List<IndexedValue<FfiOnlineTrackMatch>>) : FoundRows {
        override val kind get() = FfiCatalogSection.TRACKS
        override val size get() = rows.size
    }

    class Albums(val rows: List<IndexedValue<FfiOnlineAlbumMatch>>) : FoundRows {
        override val kind get() = FfiCatalogSection.ALBUMS
        override val size get() = rows.size
    }
}

/** The part of the catalog that is shown under the chosen tab. */
private class CatalogFound(
    val blocks: List<FoundRows>,
    /** The kinds that are still looked up. */
    val pending: List<FfiCatalogSection>,
    val provider: String?,
) {
    val rows = blocks.sumOf { it.size }

    /** How many of the page's items they take. */
    val items = blocks.sumOf { if (it is FoundRows.Artists) 2 else it.size + 1 } + pending.size
}

private fun foundInCatalog(
    state: AppUiState,
    results: FfiSearchResults?,
    library: LibraryFound,
    states: CatalogStates,
): CatalogFound {
    val chosen = state.searchFilter.kind
    val blocks = when (chosen) {
        null -> arrangedBelow(state.catalog.blocks) { results.catalogRowsOf(it) }
        else -> arrangedBelow(emptyList()) { kind -> if (kind == chosen) results.catalogRowsOf(kind) else 0 }
    }
    // What stands above already is not offered again.
    val songsAbove = library.tracks.mapTo(HashSet()) { it.id }
    val albumsAbove = library.albums.mapTo(HashSet()) { it.id }
    fun shownOf(block: CatalogBlock): FoundRows {
        fun <T> List<T>?.ofBlock() = orEmpty().withIndex().toList().subList(block.from, block.until)
        return when (block.kind) {
            FfiCatalogSection.ARTISTS -> FoundRows.Artists(results?.onlineArtists.ofBlock())
            FfiCatalogSection.TRACKS -> FoundRows.Songs(
                results?.onlineTracks.ofBlock().filterNot { state.ownedRemoteTrackIds[acquireTrackKey(it.value)] in songsAbove },
            )
            FfiCatalogSection.ALBUMS -> FoundRows.Albums(
                results?.onlineAlbums.ofBlock()
                    .filterNot { states.hasWhole(it.value) && states.inLibrary(it.value)?.id in albumsAbove },
            )
        }
    }
    // A block of which nothing shows does not part its neighbours.
    val shown = buildList<CatalogBlock> { blocks.filter { shownOf(it).size > 0 }.forEach { goOnWith(it) } }
    return CatalogFound(
        blocks = shown.map(::shownOf),
        pending = state.catalog.pending.filter { chosen == null || it == chosen },
        provider = results?.remoteProvider?.trim()?.takeIf { it.isNotEmpty() },
    )
}

private fun foundSongRow(at: Int, song: FfiOnlineTrackMatch) = "rtr_${at}_${acquireTrackKey(song)}"

private fun LazyListScope.catalogResults(
    found: CatalogFound,
    isAsking: Boolean,
    card: CatalogCard?,
    gap: FfiCatalogGap?,
    offersMusicBrainz: Boolean,
    state: AppUiState,
    states: CatalogStates,
    actions: CatalogActions,
    clips: ClipView?,
    wide: Boolean,
    first: Boolean,
    heading: FocusRequester,
    cardTitle: FocusRequester,
    onSearchMusicBrainz: () -> Unit,
    onMissedAgain: () -> Unit,
    noticeActions: CatalogNoticeActions,
) {
    val hasRows = found.rows > 0

    if (hasRows || isAsking && card == null) {
        item(key = "catalog") {
            SearchHeading(
                title = stringResource(R.string.search_catalog_heading),
                note = if (isAsking) stringResource(R.string.search_searching) else found.provider?.let(::providerName),
                modifier = Modifier.partHeading(first),
                focus = heading,
            )
        }
    }
    val firstSongs = found.blocks.find { it is FoundRows.Songs }
    val legendOfAlbums = found.blocks.find { it is FoundRows.Albums }.takeIf { firstSongs == null }
    found.blocks.forEachIndexed { nth, block ->
        when (block) {
            is FoundRows.Artists -> {
                item(key = "catalog_artists_$nth") { CatalogSubheading(stringResource(R.string.android_library_cat_artists)) }
                item(key = "catalog_artists_row_$nth") {
                    // The first tile stands on the margin, the row runs to the edges of the page.
                    LazyRow(
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                        contentPadding = PaddingValues(horizontal = 16.dp),
                        modifier = Modifier.reachesOver(start = 16.dp, end = 16.dp),
                    ) {
                        items(block.rows, key = { (at, artist) -> "rar_${at}_${artist.id}" }) { (_, artist) ->
                            RemoteArtistCard(artist = artist, onClick = { actions.openArtist(artist) })
                        }
                    }
                }
            }
            is FoundRows.Songs -> {
                item(key = "catalog_songs_$nth") {
                    CatalogSubheading(stringResource(R.string.android_library_cat_tracks)) {
                        if (block === firstSongs) CatalogLegend(state.folder, actions)
                    }
                }
                items(block.rows, key = { (at, song) -> foundSongRow(at, song) }) { (_, song) ->
                    CatalogSong(
                        song, states.of(song), state.folder, actions, wide = wide, listed = states.isListed(song), clips = clips,
                        isPlaying = state.playsSong(states.songId(song)),
                    )
                }
            }
            is FoundRows.Albums -> {
                item(key = "catalog_albums_$nth") {
                    CatalogSubheading(stringResource(R.string.android_library_cat_albums)) {
                        if (block === legendOfAlbums) CatalogLegend(state.folder, actions, songs = false)
                    }
                }
                items(block.rows, key = { (at, album) -> "ral_${at}_${album.id}" }) { (_, album) ->
                    CatalogAlbum(
                        album, states.of(album), state.folder, actions, listed = states.isListed(album),
                        isPlaying = state.playsAlbum(states.inLibrary(album)),
                    )
                }
            }
        }
    }
    items(found.pending, key = { "pending_$it" }) { kind ->
        val goesOn = kind == found.pending.first() && kind == found.blocks.lastOrNull()?.kind
        CatalogPlace(kind, isNamed = !goesOn)
    }
    if (gap != null) {
        item(key = "missed") {
            MissedLine(gapWords(gap), state.catalog.isWaiting, onTryAgain = onMissedAgain, onTrySources = noticeActions.onTrySources)
        }
    }
    if (offersMusicBrainz) {
        item(key = "musicbrainz") { SearchMusicBrainz(onSearchMusicBrainz) }
    }
    if (card != null) {
        item(key = "catalog_notice") {
            CatalogNotice(
                card = card,
                tab = state.searchFilter,
                actions = noticeActions,
                focus = cardTitle,
                modifier = Modifier.partHeading(first && !hasRows),
            )
        }
    }
}

/** Where rows of [kind] may still come, as high whatever is looked for. It follows rows of its kind without a name. */
@Composable
private fun CatalogPlace(kind: FfiCatalogSection, isNamed: Boolean) {
    val colors = LocalSoulbeetColors.current
    val name = when (kind) {
        FfiCatalogSection.ARTISTS -> R.string.android_library_cat_artists
        FfiCatalogSection.TRACKS -> R.string.android_library_cat_tracks
        FfiCatalogSection.ALBUMS -> R.string.android_library_cat_albums
    }
    Column(Modifier.clearAndSetSemantics {}, verticalArrangement = Arrangement.spacedBy(SongGap)) {
        if (isNamed) CatalogSubheading(stringResource(name))
        if (kind == FfiCatalogSection.ARTISTS) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                modifier = Modifier.height(PlaceRows).padding(top = 6.dp),
            ) {
                repeat(3) { Box(Modifier.size(76.dp).background(colors.surfaceHigh, SoulbeetShapes.full)) }
            }
        } else {
            Column(Modifier.height(PlaceRows), verticalArrangement = Arrangement.spacedBy(SongGap)) {
                repeat(2) { LoadingSongRow(Modifier.songRow(SongGap, last = false)) }
            }
        }
    }
}

private val PlaceRows = SongHeight * 2 + SongGap

/** The same with [note] before each press. */
private fun CatalogNoticeActions.pressing(note: (CatalogPress) -> Unit) = CatalogNoticeActions(
    onTryAgain = { note(CatalogPress.TRY_AGAIN); onTryAgain() },
    onMusicBrainz = { note(CatalogPress.MUSICBRAINZ); onMusicBrainz() },
    onDefault = { note(CatalogPress.DEFAULT); onDefault() },
    onTrySources = onTrySources,
    onSettings = onSettings,
    onShowAll = { note(CatalogPress.SHOW_ALL); onShowAll() },
)

@Composable
private fun SearchNote(text: String) {
    Text(
        text = text,
        style = LocalSoulbeetTypography.current.bodySm,
        color = LocalSoulbeetColors.current.textSecondary,
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 4.dp)
            .semantics { liveRegion = LiveRegionMode.Polite },
    )
}

/** Asks the larger catalog for the same words. */
@Composable
private fun SearchMusicBrainz(onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Row(
        modifier = Modifier
            .reachesOver(start = 12.dp, end = 12.dp)
            .clip(SoulbeetShapes.sm)
            .clickable(role = Role.Button, onClick = onClick)
            .heightIn(min = 48.dp)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(
            text = stringResource(R.string.search_musicbrainz),
            style = LocalSoulbeetTypography.current.body.copy(
                fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium,
            ),
            color = colors.textSecondary,
        )
        Icon(Icons.Filled.ChevronRight, contentDescription = null, tint = colors.textSecondary, modifier = Modifier.size(16.dp))
    }
}

/** The picture of an artist, or the first letter of the name. */
@Composable
internal fun ArtistPicture(artist: FfiOnlineArtistMatch, size: Dp) {
    val colors = LocalSoulbeetColors.current
    val url = artist.pictureUrl?.trim()?.takeIf { it.isNotEmpty() }
    val letter: @Composable () -> Unit = {
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier
                .fillMaxSize()
                .background(
                    Brush.linearGradient(
                        colors = listOf(colors.surfaceHigh, colors.surfaceLow),
                        start = Offset.Zero,
                        end = Offset(120f, 120f),
                    ),
                ),
        ) {
            Text(
                text = artist.name.trim().take(1).uppercase(),
                style = LocalSoulbeetTypography.current.titleMd,
                color = colors.textMuted,
            )
        }
    }
    Box(Modifier.size(size).clip(SoulbeetShapes.full).border(1.dp, colors.borderSubtle, SoulbeetShapes.full)) {
        if (url == null) return@Box letter()
        SubcomposeAsyncImage(
            model = ImageRequest.Builder(LocalContext.current).data(url).crossfade(true).build(),
            // Its name always stands beside it.
            contentDescription = null,
            contentScale = ContentScale.Crop,
            loading = { letter() },
            error = { letter() },
            modifier = Modifier.fillMaxSize(),
        )
    }
}

private val TileWidest = 104.dp

@Composable
internal fun RemoteArtistCard(
    artist: FfiOnlineArtistMatch,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val fans = fanWords(artist.fanCount)
    val subtitle = fans?.whole ?: artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() }
    // Where "fans" has no room in the tile, the number stands alone and is read out with the word.
    val measurer = rememberTextMeasurer()
    val style = LocalTextStyle.current.merge(type.monoXs)
    val widest = with(LocalDensity.current) { TileWidest.roundToPx() }
    val short = fans?.takeIf { measurer.measure(it.whole, style).size.width > widest }?.number

    Column(
        modifier = modifier
            // Its widest part begins and ends the tile, so nothing stands left of the first one.
            .widthIn(min = 76.dp, max = TileWidest)
            .clip(SoulbeetShapes.md)
            .clickable(onClick = onClick)
            .padding(vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        ArtistPicture(artist, size = 76.dp)
        Text(
            text = artist.name,
            style = type.bodySm,
            color = colors.textPrimary,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
        if (subtitle != null) {
            Text(
                text = short ?: subtitle,
                modifier = if (short == null) Modifier else Modifier.semantics { contentDescription = subtitle },
                style = type.monoXs,
                color = colors.textMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textAlign = TextAlign.Center,
            )
        }
    }
}
