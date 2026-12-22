package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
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
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.QueueMusic
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.CalendarMonth
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Shuffle
import androidx.compose.material.icons.outlined.OfflinePin
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.RemoveCircleOutline
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.flow.distinctUntilChanged
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.R
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.SheetList
import org.soulbeet.app.ui.components.sheetSection
import org.soulbeet.app.ui.localizedLabel
import org.soulbeet.app.ui.localizedMixTitle
import org.soulbeet.app.ui.localizedPreparationStatusLabel
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.LibraryRefreshBox
import org.soulbeet.app.ui.components.OfflineDownloadActionButton
import org.soulbeet.app.ui.components.OfflineDownloadIconButton
import org.soulbeet.app.ui.components.PlaylistArtwork
import org.soulbeet.app.ui.components.PreparingPulseDot
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.components.UndoPlace
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.overEnd
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.app.ui.components.tabIcon
import org.soulbeet.app.ui.components.tabListPadding
import org.soulbeet.app.ui.components.undoNoticeAt
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackSort
import java.text.NumberFormat

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun LibraryScreen(
    state: AppUiState,
    artAuthority: String,
    bottomContentPadding: PaddingValues,
    onToggleOfflineOnly: () -> Unit,
    onSelectCategory: (LibraryCategory) -> Unit,
    onOpenPlaylist: (FfiPlaylist) -> Unit,
    onOpenAlbum: (FfiAlbum) -> Unit,
    onOpenArtist: (FfiArtist) -> Unit,
    onTogglePin: (target: FfiPinTarget, label: String) -> Unit,
    onPlayQueue: (tracks: List<FfiTrack>, startIndex: Int, sourceLabel: String) -> Unit,
    onPlayTriageCard: (TriageCardItem) -> Unit,
    onStarTrack: (FfiTrack) -> Unit,
    onRemoveTrack: (FfiTrack) -> Unit,
    onAddToPlaylist: (FfiTrack) -> Unit,
    onShareTrack: (FfiTrack) -> Unit,
    onPlayNextTrack: ((FfiTrack) -> Unit)? = null,
    onAddTrackToQueue: ((FfiTrack) -> Unit)? = null,
    onStartTrackRadio: ((FfiTrack) -> Unit)? = null,
    onSoundProfileTrack: ((FfiTrack) -> Unit)? = null,
    onGoToTrackAlbum: ((FfiTrack) -> Unit)? = null,
    onGoToTrackArtist: ((FfiTrack) -> Unit)? = null,
    onCreatePlaylist: (name: String, comment: String?) -> Unit,
    onKeepDiscovery: (FfiDiscoveryTrack) -> Unit,
    onDropDiscovery: (FfiDiscoveryTrack) -> Unit,
    onLibraryTrackQueryChange: (String) -> Unit,
    onSelectLibraryTrackSort: (FfiTrackSort) -> Unit,
    onToggleLibraryTrackSortOrder: () -> Unit,
    onLoadMoreLibraryTracks: () -> Unit,
    onRetryLibraryTracks: () -> Unit,
    onPlayAllLibraryTracks: () -> Unit,
    onPlayShuffledLibraryTracks: () -> Unit,
    onPlayAllStarredTracks: (sourceLabel: String) -> Unit = {},
    onPlayShuffledStarredTracks: (sourceLabel: String) -> Unit = {},
    onOpenMix: (ContextualMixUi) -> Unit = {},
    onTriggerSync: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val focusManager = LocalFocusManager.current
    val cacheStats = state.cacheStats
    val usedBytes = cacheStats?.totalAudioBytes?.toLong() ?: 0L
    val maxBytes = state.config.cacheMaxAudioBytes
        ?: cacheStats?.maxAudioBytes?.toLong()
        ?: (4L * 1024L * 1024L * 1024L)
    val budgetFrac = FormattingUtils.cacheBudgetFraction(usedBytes, maxBytes)
    val isLibraryReady = state.hasLoadedLibrarySnapshot && !state.isCompletingInitialSync
    var showCreatePlaylistDialog by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()
    val currentState by rememberUpdatedState(state)
    val currentLoadMore by rememberUpdatedState(onLoadMoreLibraryTracks)

    LaunchedEffect(listState) {
        snapshotFlow {
            val layoutInfo = listState.layoutInfo
            val lastVisible = layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: -1
            lastVisible to layoutInfo.totalItemsCount
        }
            .distinctUntilChanged()
            .collect { (lastVisible, totalItems) ->
                val s = currentState
                if (s.libraryCategory == LibraryCategory.TRACKS &&
                    s.libraryTracksHasMore &&
                    !s.libraryTracksLoading &&
                    s.libraryTracksError == null &&
                    totalItems > 0 &&
                    lastVisible >= totalItems - 10
                ) {
                    currentLoadMore()
                }
            }
    }

    val listPadding = bottomContentPadding.tabListPadding()
    LibraryRefreshBox(
        isRefreshing = state.isSyncing,
        libraryOpenFailed = state.libraryOpenFailed,
        onRefresh = onTriggerSync,
        errorBottomPadding = listPadding.calculateBottomPadding(),
        modifier = modifier.fillMaxSize(),
    ) {
    LazyColumn(
        state = listState,
        modifier = Modifier.fillMaxSize(),
        contentPadding = listPadding,
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        // 1. Pinned Offline Only Switch + Cache Disk Budget Meter
        item(key = "offline_budget_card") {
            val offlineGold = colors.gold
            val offlineGoldBorder = colors.gold.copy(alpha = 0.45f)
            val offlineGoldInk = colors.leafInk
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.lg,
                border = BorderStroke(
                    1.dp,
                    if (state.config.offlineOnly) offlineGoldBorder else colors.borderSubtle,
                ),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(16.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.CloudOff,
                                contentDescription = null,
                                tint = if (state.config.offlineOnly) offlineGold else colors.textMuted,
                            )
                            Column {
                                Text(
                                    text = stringResource(R.string.android_common_offline_only_mode),
                                    style = type.body,
                                    color = colors.textPrimary,
                                )
                                Text(
                                    text = stringResource(
                                        if (state.config.offlineOnly) {
                                            R.string.android_library_playing_cached_only
                                        } else {
                                            R.string.android_library_streaming_plus_cache
                                        },
                                    ),
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                )
                            }
                        }
                        Switch(
                            checked = state.config.offlineOnly,
                            onCheckedChange = { onToggleOfflineOnly() },
                            colors = SwitchDefaults.colors(
                                checkedThumbColor = offlineGoldInk,
                                checkedTrackColor = offlineGold,
                                uncheckedThumbColor = colors.textMuted,
                                uncheckedTrackColor = colors.surfaceHigh,
                            ),
                        )
                    }

                    // Cache Disk Budget Meter
                    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            val cachedCount = (cacheStats?.cachedTrackCount ?: 0UL).toInt()
                            val cachedTracksUpper = pluralStringResource(
                                R.plurals.android_plural_tracks_upper,
                                cachedCount,
                                cachedCount,
                            )
                            Text(
                                text = stringResource(R.string.android_library_offline_cache_header, cachedTracksUpper),
                                style = type.monoXs,
                                color = colors.textMuted,
                            )
                            Text(
                                text = FormattingUtils.formatCacheBudget(usedBytes, maxBytes),
                                style = type.monoXs,
                                color = colors.leafText,
                            )
                        }
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(6.dp)
                                .clip(SoulbeetShapes.full)
                                .background(colors.surfaceHigh),
                        ) {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth(budgetFrac.coerceAtLeast(if (usedBytes > 0L) 0.02f else 0f))
                                    .height(6.dp)
                                    .background(colors.leafSolid),
                            )
                        }
                    }
                }
            }
        }

        // 2. Category Filter Chips
        item(key = "library_categories") {
            LazyRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                items(LibraryCategory.entries) { cat ->
                    val selected = state.libraryCategory == cat
                    Surface(
                        onClick = { onSelectCategory(cat) },
                        color = if (selected) colors.leafSurface else colors.surfaceHigh,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(
                            1.dp,
                            if (selected) colors.leafText.copy(alpha = 0.45f) else colors.borderSubtle,
                        ),
                        modifier = Modifier.heightIn(min = 48.dp),
                    ) {
                        Box(
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = cat.localizedLabel(),
                                style = type.bodySm,
                                color = if (selected) colors.leafText else colors.textSecondary,
                            )
                        }
                    }
                }
            }
        }

        // 3. Category Contents
        when (state.libraryCategory) {
            LibraryCategory.PLAYLISTS -> {
                val userPlaylists = state.userPlaylists
                val discoveryAndMixPlaylists = state.discoveryAndMixPlaylists
                val preparingMixes = state.preparingMixesForPlaylistList
                val totalDiscoveryAndMixCount = discoveryAndMixPlaylists.size + preparingMixes.size
                item(key = "section_user_playlists") {
                    PlaylistSectionHeader(
                        icon = Icons.AutoMirrored.Filled.QueueMusic,
                        iconTint = colors.leafText,
                        title = stringResource(R.string.android_home_your_playlists),
                        count = if (isLibraryReady || userPlaylists.isNotEmpty()) userPlaylists.size else null,
                        actionLabel = stringResource(R.string.android_common_new_playlist),
                        actionEnabled = !state.config.offlineOnly && !state.playlistMutationInFlight,
                        onActionClick = { showCreatePlaylistDialog = true },
                    )
                }
                if (!isLibraryReady && userPlaylists.isEmpty()) {
                    item(key = "loading_user_playlists") {
                        LoadingLibraryNotice(
                            stringResource(
                                if (state.isCompletingInitialSync) {
                                    R.string.android_library_syncing_playlists
                                } else {
                                    R.string.android_library_loading_playlists
                                },
                            ),
                        )
                    }
                } else if (userPlaylists.isEmpty()) {
                    item(key = "empty_user_playlists") {
                        EmptyLibraryNotice(stringResource(R.string.android_library_empty_playlists))
                    }
                } else {
                    items(userPlaylists, key = { "user_${it.id}" }) { pl ->
                        val target = FfiPinTarget.Playlist(pl.id)
                        val isPinned = state.pinnedTargets.any { it.target == target }
                        val isPlaylistActive = pl.id == state.activePlayingPlaylistId ||
                            isActiveMixSlug(
                                state.activePlayingMixSlug,
                                resolvePlaylistSleeveSlug(pl.name, pl.slug, pl.kind),
                            )
                        PinnableContainerRow(
                            title = pl.name,
                            subtitle = pluralStringResource(
                                R.plurals.android_plural_tracks,
                                pl.songCount.toInt(),
                                pl.songCount.toInt(),
                            ),
                            coverArtId = pl.coverArtId,
                            artAuthority = artAuthority,
                            isPinned = isPinned,
                            downloadProgress = state.pinningTargets[target],
                            fallbackKind = ArtworkFallbackKind.PLAYLIST,
                            playlistSlug = pl.slug,
                            playlistKind = pl.kind,
                            isActive = isPlaylistActive,
                            onClick = { onOpenPlaylist(pl) },
                            onTogglePin = { onTogglePin(target, pl.name) },
                        )
                    }
                }
                if (totalDiscoveryAndMixCount > 0) {
                    item(key = "section_discovery_mixes") {
                        PlaylistSectionHeader(
                            icon = AppTab.DISCOVER.tabIcon(),
                            iconTint = colors.accentText,
                            title = stringResource(R.string.android_home_discovery_mixes),
                            count = totalDiscoveryAndMixCount,
                        )
                    }
                    items(discoveryAndMixPlaylists, key = { "mix_${it.id}" }) { pl ->
                        val preparingMix = state.preparingMixForPlaylist(pl)
                        val mixTitle = state.contextualMixes.firstOrNull {
                            it.navidromePlaylistId == pl.id || it.slug == pl.slug
                        }?.localizedMixTitle() ?: pl.name
                        if (pl.songCount == 0L && preparingMix != null) {
                            PreparingMixPlaylistRow(
                                title = mixTitle,
                                mix = preparingMix,
                                coverArtId = pl.coverArtId,
                                artAuthority = artAuthority,
                                playlistSlug = pl.slug ?: preparingMix.slug,
                                playlistKind = pl.kind,
                                onClick = { onOpenMix(preparingMix) },
                            )
                        } else {
                            val target = FfiPinTarget.Playlist(pl.id)
                            val isPinned = state.pinnedTargets.any { it.target == target }
                            val (tagLabel, tagIcon, tagTint, tagBg) = when (pl.kind) {
                                "seasonal" -> Quad(
                                    stringResource(R.string.android_mix_badge_seasonal),
                                    Icons.Filled.CalendarMonth,
                                    colors.gold,
                                    colors.goldSurface,
                                )
                                "moment" -> Quad(
                                    stringResource(R.string.android_mix_badge_moment),
                                    Icons.Filled.Schedule,
                                    colors.leafText,
                                    colors.leafSurface,
                                )
                                "discovery" -> Quad(
                                    stringResource(R.string.android_mix_badge_rolling),
                                    AppTab.DISCOVER.tabIcon(),
                                    colors.accentText,
                                    colors.accentSurface,
                                )
                                else -> Quad(
                                    stringResource(R.string.android_mix_badge_smart),
                                    Icons.Filled.AutoAwesome,
                                    colors.accentText,
                                    colors.accentSurface,
                                )
                            }
                            val isPlaylistActive = pl.id == state.activePlayingPlaylistId ||
                                isActiveMixSlug(
                                    state.activePlayingMixSlug,
                                    resolvePlaylistSleeveSlug(pl.name, pl.slug, pl.kind),
                                )
                            val trackCountStr = pluralStringResource(
                                R.plurals.android_plural_tracks,
                                pl.songCount.toInt(),
                                pl.songCount.toInt(),
                            )
                            val subtitleText = if (preparingMix != null) {
                                val prepStatus = preparingMix.localizedPreparationStatusLabel()
                                    ?: stringResource(R.string.android_mix_prep_filling)
                                "$trackCountStr · $prepStatus"
                            } else {
                                trackCountStr
                            }
                            PinnableContainerRow(
                                title = mixTitle,
                                subtitle = subtitleText,
                                coverArtId = pl.coverArtId,
                                artAuthority = artAuthority,
                                isPinned = isPinned,
                                downloadProgress = state.pinningTargets[target],
                                fallbackKind = ArtworkFallbackKind.PLAYLIST,
                                playlistSlug = pl.slug,
                                playlistKind = pl.kind,
                                isActive = isPlaylistActive,
                                badgeLabel = tagLabel,
                                badgeIcon = tagIcon,
                                badgeColor = tagTint,
                                badgeBackground = tagBg,
                                onClick = { onOpenPlaylist(pl) },
                                onTogglePin = { onTogglePin(target, mixTitle) },
                            )
                        }
                    }
                    items(preparingMixes, key = { "preparing_mix_${it.slug}" }) { mix ->
                        PreparingMixPlaylistRow(
                            title = mix.localizedMixTitle(),
                            mix = mix,
                            coverArtId = null,
                            artAuthority = artAuthority,
                            playlistSlug = mix.slug,
                            playlistKind = mix.kind,
                            onClick = { onOpenMix(mix) },
                        )
                    }
                }
            }

            LibraryCategory.TRACKS -> {
                item(key = "tracks_search_bar") {
                    OutlinedTextField(
                        value = state.libraryTrackQuery,
                        onValueChange = onLibraryTrackQueryChange,
                        placeholder = {
                            Text(
                                text = stringResource(R.string.android_library_filter_tracks_hint),
                                style = type.body,
                                color = colors.textMuted,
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
                            if (state.libraryTrackQuery.isNotEmpty()) {
                                IconButton(
                                    onClick = { onLibraryTrackQueryChange("") },
                                    modifier = Modifier.size(48.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Filled.Close,
                                        contentDescription = stringResource(R.string.android_library_clear_filter_cd),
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
                            onSearch = { focusManager.clearFocus() },
                        ),
                        modifier = Modifier.fillMaxWidth(),
                    )
                }

                item(key = "tracks_sort_bar") {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Surface(
                            onClick = onToggleLibraryTrackSortOrder,
                            color = colors.surfaceHigh,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier.heightIn(min = 40.dp),
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                Icon(
                                    imageVector = if (state.libraryTrackSortAsc) {
                                        Icons.Filled.ArrowUpward
                                    } else {
                                        Icons.Filled.ArrowDownward
                                    },
                                    contentDescription = stringResource(
                                        if (state.libraryTrackSortAsc) {
                                            R.string.android_library_sort_asc_cd
                                        } else {
                                            R.string.android_library_sort_desc_cd
                                        },
                                    ),
                                    tint = colors.leafText,
                                    modifier = Modifier.size(16.dp),
                                )
                                Text(
                                    text = stringResource(
                                        if (state.libraryTrackSortAsc) {
                                            R.string.android_library_asc_short
                                        } else {
                                            R.string.android_library_desc_short
                                        },
                                    ),
                                    style = type.monoXs,
                                    color = colors.textSecondary,
                                )
                            }
                        }

                        LazyRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            modifier = Modifier.weight(1f),
                        ) {
                            items(FfiTrackSort.entries) { sortOption ->
                                val selected = state.libraryTrackSort == sortOption
                                Surface(
                                    onClick = { onSelectLibraryTrackSort(sortOption) },
                                    color = if (selected) colors.leafSurface else colors.surface,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(
                                        1.dp,
                                        if (selected) colors.leafText.copy(alpha = 0.45f) else colors.borderSubtle,
                                    ),
                                    modifier = Modifier.heightIn(min = 40.dp),
                                ) {
                                    Box(
                                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        Text(
                                            text = sortOption.localizedLabel(),
                                            style = type.bodySm,
                                            color = if (selected) colors.leafText else colors.textSecondary,
                                            maxLines = 1,
                                            softWrap = false,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }

                item(key = "tracks_action_bar") {
                    val formattedTotal = remember(state.libraryTracksTotal) {
                        NumberFormat.getIntegerInstance().format(state.libraryTracksTotal)
                    }
                    val totalInt = state.libraryTracksTotal.coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
                    val trimmedQuery = state.libraryTrackQuery.trim()
                    val countText = when {
                        (!isLibraryReady || state.libraryTracksLoading) && state.libraryTracks.isEmpty() ->
                            stringResource(
                                if (state.isCompletingInitialSync) {
                                    R.string.android_library_syncing_tracks
                                } else {
                                    R.string.android_common_loading_tracks
                                },
                            )
                        trimmedQuery.isNotEmpty() -> pluralStringResource(
                            R.plurals.android_plural_matching_tracks,
                            totalInt,
                            formattedTotal,
                        )
                        else -> pluralStringResource(
                            R.plurals.android_plural_formatted_tracks,
                            totalInt,
                            formattedTotal,
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = countText,
                            style = type.monoXs,
                            color = colors.textMuted,
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            Button(
                                onClick = onPlayAllLibraryTracks,
                                enabled = state.libraryTracks.isNotEmpty(),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = colors.leafSolid,
                                    contentColor = colors.leafInk,
                                ),
                                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                                shape = SoulbeetShapes.full,
                            ) {
                                Icon(
                                    imageVector = Icons.Filled.PlayArrow,
                                    contentDescription = null,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(modifier = Modifier.width(4.dp))
                                Text(text = stringResource(R.string.android_common_play_all), style = type.bodySm)
                            }
                            OutlinedButton(
                                onClick = onPlayShuffledLibraryTracks,
                                enabled = state.libraryTracks.isNotEmpty(),
                                border = BorderStroke(1.dp, colors.borderDefault),
                                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                                shape = SoulbeetShapes.full,
                            ) {
                                Icon(
                                    imageVector = Icons.Filled.Shuffle,
                                    contentDescription = null,
                                    tint = colors.textPrimary,
                                    modifier = Modifier.size(16.dp),
                                )
                                Spacer(modifier = Modifier.width(4.dp))
                                Text(text = stringResource(R.string.android_common_shuffle), style = type.bodySm, color = colors.textPrimary)
                            }
                        }
                    }
                }

                if (state.libraryTracksError != null) {
                    item(key = "tracks_error_banner") {
                        Surface(
                            color = colors.crimsonSurface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 14.dp, vertical = 12.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = state.libraryTracksError,
                                    style = type.bodySm,
                                    color = colors.crimsonText,
                                    modifier = Modifier.weight(1f),
                                )
                                Spacer(modifier = Modifier.width(8.dp))
                                TextButton(onClick = onRetryLibraryTracks) {
                                    Text(
                                        text = stringResource(R.string.android_common_retry),
                                        style = type.bodySm,
                                        color = colors.textPrimary,
                                    )
                                }
                            }
                        }
                    }
                }

                if ((!isLibraryReady || state.libraryTracksLoading) && state.libraryTracks.isEmpty()) {
                    item(key = "tracks_loading") {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(vertical = 32.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                modifier = Modifier.size(28.dp),
                                strokeWidth = 2.5.dp,
                            )
                        }
                    }
                } else if (state.libraryTracks.isEmpty()) {
                    if (state.libraryTracksError == null) {
                        item(key = "empty_tracks") {
                            val trimmed = state.libraryTrackQuery.trim()
                            val msg = when {
                                trimmed.isNotEmpty() -> stringResource(R.string.android_library_no_tracks_match, trimmed)
                                state.config.offlineOnly -> stringResource(R.string.android_library_no_downloads_offline)
                                else -> stringResource(R.string.android_library_no_tracks_synced)
                            }
                            EmptyLibraryNotice(msg)
                        }
                    }
                } else {
                    itemsIndexed(state.libraryTracks, key = { _, t -> "trk_${t.id}" }) { index, track ->
                        val isCached = state.offlineTrackIds.contains(track.id)
                        val tracksSourceLabel = stringResource(R.string.android_library_cat_tracks)
                        TrackRow(
                            title = track.title,
                            artist = track.artistName,
                            durationSecs = track.durationSecs,
                            coverArtId = track.coverArtId,
                            artAuthority = artAuthority,
                            isPlaying = state.playback.currentTrackId == track.id,
                            isOfflineCached = isCached,
                            isUnavailableOffline = state.config.offlineOnly && !isCached,
                            isStarred = track.starred,
                            userRating = track.userRating.toInt(),
                            onClick = { onPlayQueue(state.libraryTracks, index, tracksSourceLabel) },
                            onStarClick = { onStarTrack(track) },
                            onRemoveClick = { onRemoveTrack(track) },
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

                    if (state.libraryTracksHasMore) {
                        item(key = "tracks_load_more") {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(vertical = 8.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                OutlinedButton(
                                    onClick = onLoadMoreLibraryTracks,
                                    enabled = !state.libraryTracksLoading,
                                    border = BorderStroke(1.dp, colors.borderDefault),
                                    shape = SoulbeetShapes.full,
                                ) {
                                    Text(
                                        text = if (state.libraryTracksLoading) {
                                            stringResource(R.string.android_common_loading)
                                        } else {
                                            stringResource(
                                                R.string.android_library_load_more_tracks,
                                                state.libraryTracks.size.toString(),
                                                state.libraryTracksTotal.toString(),
                                            )
                                        },
                                        style = type.bodySm,
                                        color = colors.textPrimary,
                                    )
                                }
                            }
                        }
                    }
                }
            }

            LibraryCategory.ARTISTS -> {
                if (!isLibraryReady && state.artists.isEmpty()) {
                    item(key = "loading_artists") {
                        LoadingLibraryNotice(
                            stringResource(
                                if (state.isCompletingInitialSync) {
                                    R.string.android_library_syncing_artists
                                } else {
                                    R.string.android_library_loading_artists
                                },
                            ),
                        )
                    }
                } else if (state.artists.isEmpty()) {
                    item(key = "empty_artists") { EmptyLibraryNotice(stringResource(R.string.android_library_empty_artists)) }
                } else {
                    items(state.artists, key = { it.id }) { artist ->
                        val target = FfiPinTarget.Artist(artist.id)
                        val isPinned = state.pinnedTargets.any { it.target == target }
                        PinnableContainerRow(
                            title = artist.name,
                            subtitle = pluralStringResource(
                                R.plurals.android_plural_albums,
                                artist.albumCount.toInt(),
                                artist.albumCount.toInt(),
                            ),
                            coverArtId = artist.coverArtId,
                            artAuthority = artAuthority,
                            isPinned = isPinned,
                            downloadProgress = state.pinningTargets[target],
                            circularArt = true,
                            fallbackKind = ArtworkFallbackKind.ARTIST,
                            onClick = { onOpenArtist(artist) },
                            onTogglePin = { onTogglePin(target, artist.name) },
                        )
                    }
                }
            }

            LibraryCategory.ALBUMS -> {
                if (!isLibraryReady && state.albums.isEmpty()) {
                    item(key = "loading_albums") {
                        LoadingLibraryNotice(
                            stringResource(
                                if (state.isCompletingInitialSync) {
                                    R.string.android_library_syncing_albums
                                } else {
                                    R.string.android_library_loading_albums
                                },
                            ),
                        )
                    }
                } else if (state.albums.isEmpty()) {
                    item(key = "empty_albums") { EmptyLibraryNotice(stringResource(R.string.android_library_empty_albums)) }
                } else {
                    items(state.albums, key = { it.id }) { album ->
                        val target = FfiPinTarget.Album(album.id)
                        val isPinned = state.pinnedTargets.any { it.target == target }
                        PinnableContainerRow(
                            title = album.name,
                            subtitle = buildString {
                                append(album.artistName)
                                album.year?.let { append(" · $it") }
                            },
                            coverArtId = album.coverArtId,
                            artAuthority = artAuthority,
                            isPinned = isPinned,
                            downloadProgress = state.pinningTargets[target],
                            fallbackKind = ArtworkFallbackKind.ALBUM,
                            onClick = { onOpenAlbum(album) },
                            onTogglePin = { onTogglePin(target, album.name) },
                        )
                    }
                }
            }

            LibraryCategory.STARRED -> {
                if (!isLibraryReady && state.starredTracks.isEmpty()) {
                    item(key = "loading_starred") {
                        LoadingLibraryNotice(
                            stringResource(
                                if (state.isCompletingInitialSync) {
                                    R.string.android_library_syncing_starred
                                } else {
                                    R.string.android_library_loading_starred
                                },
                            ),
                        )
                    }
                } else if (state.starredTracks.isEmpty()) {
                    item(key = "empty_starred") { EmptyLibraryNotice(stringResource(R.string.android_library_empty_starred)) }
                } else {
                    item(key = "starred_action_bar") {
                        val starredSourceLabel = stringResource(R.string.android_library_cat_starred)
                        StarredActionBar(
                            trackCount = state.starredTracks.size,
                            onPlayAll = { onPlayAllStarredTracks(starredSourceLabel) },
                            onShuffle = { onPlayShuffledStarredTracks(starredSourceLabel) },
                        )
                    }
                    itemsIndexed(state.starredTracks, key = { _, t -> "star_${t.id}" }) { index, track ->
                        val isCached = state.offlineTrackIds.contains(track.id)
                        val starredSourceLabel = stringResource(R.string.android_library_cat_starred)
                        TrackRow(
                            title = track.title,
                            artist = track.artistName,
                            durationSecs = track.durationSecs,
                            coverArtId = track.coverArtId,
                            artAuthority = artAuthority,
                            isPlaying = state.playback.currentTrackId == track.id,
                            isOfflineCached = isCached,
                            isUnavailableOffline = state.config.offlineOnly && !isCached,
                            isStarred = true,
                            userRating = track.userRating.toInt(),
                            onClick = { onPlayQueue(state.starredTracks, index, starredSourceLabel) },
                            onStarClick = { onStarTrack(track) },
                            onRemoveClick = { onRemoveTrack(track) },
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
            }

            LibraryCategory.DISCOVERY -> {
                if (!isLibraryReady && state.triageDeck.isEmpty()) {
                    item(key = "loading_discovery") {
                        LoadingLibraryNotice(
                            stringResource(
                                if (state.isCompletingInitialSync) {
                                    R.string.android_discover_syncing_tracks
                                } else {
                                    R.string.android_discover_loading_tracks
                                },
                            ),
                        )
                    }
                } else if (state.triageDeck.isEmpty()) {
                    item(key = "empty_discovery") { EmptyLibraryNotice(stringResource(R.string.android_library_empty_discovery)) }
                } else {
                    items(state.triageDeck, key = { "disc_${it.discovery.id}" }) { card ->
                        val disc = card.discovery
                        val songId = disc.songId
                        val isCached = card.isOfflineCached
                        TrackRow(
                            title = disc.title,
                            artist = disc.artist,
                            durationSecs = card.track?.durationSecs,
                            coverArtId = card.track?.coverArtId,
                            artAuthority = artAuthority,
                            isPlaying = songId != null && state.playback.currentTrackId == songId,
                            isOfflineCached = isCached,
                            isUnavailableOffline = state.config.offlineOnly && !isCached,
                            isPendingDiscovery = true,
                            discoveryExpiryLabel = FormattingUtils.formatUrgentExpiryCountdown(disc.expiresAt),
                            userRating = card.track?.userRating?.toInt() ?: 0,
                            onClick = {
                                onPlayTriageCard(card)
                            },
                            onKeepClick = { onKeepDiscovery(disc) },
                            onDropClick = { onDropDiscovery(disc) },
                        )
                    }
                }
            }

            LibraryCategory.OFFLINE -> {
                if (!isLibraryReady && state.offlineTracks.isEmpty()) {
                    item(key = "loading_offline") {
                        LoadingLibraryNotice(
                            stringResource(
                                if (state.isCompletingInitialSync) {
                                    R.string.android_library_syncing_cached
                                } else {
                                    R.string.android_library_loading_cached
                                },
                            ),
                        )
                    }
                } else if (state.offlineTracks.isEmpty()) {
                    item(key = "empty_offline") {
                        EmptyLibraryNotice(stringResource(R.string.android_library_empty_cached))
                    }
                } else {
                    itemsIndexed(state.offlineTracks, key = { _, t -> "off_${t.id}" }) { index, track ->
                        val cachedSourceLabel = stringResource(R.string.android_library_cat_cached)
                        TrackRow(
                            title = track.title,
                            artist = track.artistName,
                            durationSecs = track.durationSecs,
                            coverArtId = track.coverArtId,
                            artAuthority = artAuthority,
                            isPlaying = state.playback.currentTrackId == track.id,
                            isOfflineCached = true,
                            isStarred = track.starred,
                            userRating = track.userRating.toInt(),
                            onClick = { onPlayQueue(state.offlineTracks, index, cachedSourceLabel) },
                            onStarClick = { onStarTrack(track) },
                            onRemoveClick = { onRemoveTrack(track) },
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
            }
        }
    }
    }

    if (showCreatePlaylistDialog) {
        PlaylistFormDialog(
            title = stringResource(R.string.android_common_new_playlist),
            confirmLabel = stringResource(R.string.android_common_create),
            initialName = "",
            initialComment = "",
            isBusy = state.playlistMutationInFlight,
            onDismiss = { showCreatePlaylistDialog = false },
            onConfirm = { name, comment ->
                showCreatePlaylistDialog = false
                onCreatePlaylist(name, comment)
            },
        )
    }
}

private data class Quad<A, B, C, D>(val first: A, val second: B, val third: C, val fourth: D)

@Composable
private fun PlaylistSectionHeader(
    icon: ImageVector,
    iconTint: Color,
    title: String,
    count: Int?,
    actionLabel: String? = null,
    actionEnabled: Boolean = true,
    onActionClick: (() -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.weight(1f),
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = iconTint,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = title,
                style = type.titleMd,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (count != null) {
                Text(
                    text = "$count",
                    style = type.monoXs,
                    color = colors.textMuted,
                )
            }
        }
        if (actionLabel != null && onActionClick != null) {
            Surface(
                onClick = onActionClick,
                enabled = actionEnabled,
                color = colors.leafSurface,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.4f)),
                modifier = Modifier.heightIn(min = 36.dp),
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Add,
                        contentDescription = null,
                        tint = if (actionEnabled) colors.leafText else colors.textDisabled,
                        modifier = Modifier.size(15.dp),
                    )
                    Text(
                        text = actionLabel,
                        style = type.monoXs,
                        color = if (actionEnabled) colors.leafText else colors.textDisabled,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
    }
}

@Composable
private fun PinnableContainerRow(
    title: String,
    subtitle: String,
    coverArtId: String?,
    artAuthority: String,
    isPinned: Boolean,
    downloadProgress: PinDownloadProgress? = null,
    circularArt: Boolean = false,
    fallbackKind: ArtworkFallbackKind = ArtworkFallbackKind.ALBUM,
    playlistSlug: String? = null,
    playlistKind: String? = null,
    isActive: Boolean = false,
    badgeLabel: String? = null,
    badgeIcon: ImageVector? = null,
    badgeColor: Color? = null,
    badgeBackground: Color? = null,
    onClick: () -> Unit,
    onTogglePin: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 64.dp)
            .clip(SoulbeetShapes.sm)
            .clickable(onClick = onClick)
            .padding(horizontal = 4.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (fallbackKind == ArtworkFallbackKind.PLAYLIST) {
            PlaylistArtwork(
                name = title,
                coverArtId = coverArtId,
                artAuthority = artAuthority,
                size = 48.dp,
                slug = playlistSlug,
                kind = playlistKind,
                shape = SoulbeetShapes.xs,
                isActive = isActive,
            )
        } else {
            TrackArtwork(
                coverArtId = coverArtId,
                artAuthority = artAuthority,
                fallbackTitle = title,
                size = 48.dp,
                shape = if (circularArt) SoulbeetShapes.full else SoulbeetShapes.xs,
                fallbackKind = fallbackKind,
            )
        }
        Spacer(modifier = Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = title,
                style = type.body,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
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
                if (badgeLabel != null) {
                    val tint = badgeColor ?: colors.accentText
                    val bg = badgeBackground ?: colors.accentSurface
                    Surface(
                        color = bg,
                        shape = SoulbeetShapes.full,
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(3.dp),
                        ) {
                            if (badgeIcon != null) {
                                Icon(
                                    imageVector = badgeIcon,
                                    contentDescription = null,
                                    tint = tint,
                                    modifier = Modifier.size(11.dp),
                                )
                            }
                            Text(
                                text = badgeLabel,
                                style = type.monoXs,
                                color = tint,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
            }
        }
        OfflineDownloadIconButton(
            isPinned = isPinned,
            downloadProgress = downloadProgress,
            onClick = onTogglePin,
            contentDescriptionTarget = title,
        )
    }
}

@Composable
private fun PreparingMixPlaylistRow(
    title: String,
    mix: ContextualMixUi,
    coverArtId: String?,
    artAuthority: String,
    playlistSlug: String?,
    playlistKind: String?,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isActive = mix.isActivelyPreparing
    val isQueued = mix.isQueued
    val statusLabel = mix.localizedPreparationStatusLabel() ?: stringResource(R.string.android_mix_prep_preparing)
    val normalizedKind = (playlistKind ?: mix.kind).lowercase(java.util.Locale.ROOT)
    val (categoryLabel, categoryIcon, categoryTint, categoryBg) = when (normalizedKind) {
        "seasonal" -> Quad(
            stringResource(R.string.android_mix_badge_seasonal),
            Icons.Filled.CalendarMonth,
            colors.gold,
            colors.goldSurface,
        )
        "moment" -> Quad(
            stringResource(R.string.android_mix_badge_moment),
            Icons.Filled.Schedule,
            colors.leafText,
            colors.leafSurface,
        )
        "discovery", "rolling" -> Quad(
            stringResource(R.string.android_mix_badge_rolling),
            AppTab.DISCOVER.tabIcon(),
            colors.accentText,
            colors.accentSurface,
        )
        else -> Quad(
            stringResource(R.string.android_mix_badge_smart),
            Icons.Filled.AutoAwesome,
            colors.accentText,
            colors.accentSurface,
        )
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 64.dp)
            .clip(SoulbeetShapes.sm)
            .clickable(onClick = onClick)
            .padding(horizontal = 4.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(modifier = Modifier.alpha(0.78f)) {
            PlaylistArtwork(
                name = title,
                coverArtId = coverArtId,
                artAuthority = artAuthority,
                size = 48.dp,
                slug = playlistSlug,
                kind = playlistKind,
                shape = SoulbeetShapes.xs,
                isActive = false,
            )
        }
        Spacer(modifier = Modifier.width(12.dp))
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = title,
                style = type.body,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                PreparingPulseDot(
                    color = if (isActive || isQueued) colors.accentText else colors.textMuted,
                    size = 6.dp,
                    animate = isActive,
                )
                Text(
                    text = statusLabel,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                Surface(
                    color = categoryBg,
                    shape = SoulbeetShapes.full,
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                    ) {
                        Icon(
                            imageVector = categoryIcon,
                            contentDescription = null,
                            tint = categoryTint,
                            modifier = Modifier.size(11.dp),
                        )
                        Text(
                            text = categoryLabel,
                            style = type.monoXs,
                            color = categoryTint,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
        }
        Box(
            modifier = Modifier.size(48.dp),
            contentAlignment = Alignment.Center,
        ) {
            if (isActive) {
                CircularProgressIndicator(
                    color = colors.accentText,
                    trackColor = colors.surfaceHighest,
                    strokeWidth = 2.dp,
                    modifier = Modifier.size(18.dp),
                )
            } else {
                Icon(
                    imageVector = Icons.Rounded.Schedule,
                    contentDescription = statusLabel,
                    tint = if (isQueued) colors.accentText else colors.textMuted,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

@Composable
private fun LoadingLibraryNotice(message: String) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(20.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            CircularProgressIndicator(
                color = colors.leafSolid,
                strokeWidth = 2.dp,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = message,
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }
    }
}

@Composable
private fun EmptyLibraryNotice(message: String) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Text(
            text = message,
            style = type.bodySm,
            color = colors.textSecondary,
            modifier = Modifier
                .fillMaxWidth()
                .padding(20.dp),
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ContainerDetailSheet(
    detail: ContainerDetailUi,
    state: AppUiState,
    artAuthority: String,
    onDismiss: () -> Unit,
    onPlayAll: () -> Unit,
    onShuffleAll: () -> Unit = {},
    onPlayIndex: (Int) -> Unit,
    onPlayTrackInDetail: ((FfiTrack) -> Unit)? = null,
    onOpenAlbum: ((FfiAlbum) -> Unit)? = null,
    onTogglePin: () -> Unit,
    onStarTrack: (FfiTrack) -> Unit,
    onAddToPlaylist: (FfiTrack) -> Unit,
    onShareTrack: (FfiTrack) -> Unit,
    onPlayNextTrack: ((FfiTrack) -> Unit)? = null,
    onAddTrackToQueue: ((FfiTrack) -> Unit)? = null,
    onStartTrackRadio: ((FfiTrack) -> Unit)? = null,
    onSoundProfileTrack: ((FfiTrack) -> Unit)? = null,
    onGoToTrackAlbum: ((FfiTrack) -> Unit)? = null,
    onGoToTrackArtist: ((FfiTrack) -> Unit)? = null,
    onShareAlbum: (ContainerDetailUi) -> Unit,
    onRemoveFromPlaylist: (FfiTrack) -> Unit,
    onRemoveFromLibrary: (FfiTrack) -> Unit,
    onRenamePlaylist: (name: String, comment: String?) -> Unit,
    onDeletePlaylist: () -> Boolean,
    onDeleteAlbum: () -> Unit = {},
    notice: UiNotice? = state.notice,
    onDismissNotice: () -> Unit = {},
    playlistMutationInFlight: Boolean = state.playlistMutationInFlight,
    deletingPlaylistId: String? = state.deletingPlaylistId,
    onUndo: (key: String) -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var showOverflowMenu by remember(detail.id) { mutableStateOf(false) }
    var showRenameDialog by remember(detail.id) { mutableStateOf(false) }
    var showDeleteConfirm by remember(detail.id) { mutableStateOf(false) }
    var showAllArtistTracks by remember(detail.id) { mutableStateOf(false) }
    var pendingDelete by remember(detail.id) { mutableStateOf(false) }
    var sawDeleteInFlight by remember(detail.id) { mutableStateOf(false) }
    val isDeletingThis = deletingPlaylistId == detail.id
    val downloadProgress = detail.pinTarget?.let { state.pinningTargets[it] }

    LaunchedEffect(isDeletingThis, showDeleteConfirm) {
        if (isDeletingThis) {
            sawDeleteInFlight = true
        } else if (sawDeleteInFlight) {
            sawDeleteInFlight = false
            pendingDelete = false
            showDeleteConfirm = false
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        SheetList(rowSpacing = 6.dp, contentKey = detail.kind to detail.id) {
            sheetSection(spacing = 16.dp) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    if (detail.kind == ContainerKind.USER_PLAYLIST || detail.kind == ContainerKind.SMART_PLAYLIST) {
                        PlaylistArtwork(
                            name = detail.title,
                            coverArtId = detail.coverArtId,
                            artAuthority = artAuthority,
                            size = 72.dp,
                            slug = detail.slug,
                            kind = detail.playlistKind,
                            shape = SoulbeetShapes.md,
                            isActive = true,
                        )
                    } else {
                        TrackArtwork(
                            coverArtId = detail.coverArtId,
                            artAuthority = artAuthority,
                            fallbackTitle = detail.title,
                            size = 72.dp,
                            shape = if (detail.kind == ContainerKind.ARTIST) SoulbeetShapes.full else SoulbeetShapes.md,
                            fallbackKind = if (detail.kind == ContainerKind.ARTIST) {
                                ArtworkFallbackKind.ARTIST
                            } else {
                                ArtworkFallbackKind.ALBUM
                            },
                        )
                    }
                    Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text(
                            text = detail.title,
                            style = type.titleMd,
                            color = colors.textPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            text = detail.subtitle,
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                        if (!detail.comment.isNullOrBlank()) {
                            Text(
                                text = detail.comment,
                                style = type.bodySm,
                                color = colors.textMuted,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    if (detail.isStaticUserPlaylist) {
                        if (playlistMutationInFlight) {
                            Box(
                                modifier = Modifier.size(48.dp),
                                contentAlignment = Alignment.Center,
                            ) {
                                CircularProgressIndicator(
                                    modifier = Modifier.size(20.dp),
                                    strokeWidth = 2.dp,
                                    color = colors.leafText,
                                    trackColor = colors.surfaceHighest,
                                )
                            }
                        } else {
                            Box {
                                IconButton(
                                    onClick = { showOverflowMenu = true },
                                    enabled = !playlistMutationInFlight,
                                    modifier = Modifier.size(48.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Filled.MoreVert,
                                        contentDescription = stringResource(R.string.android_library_playlist_actions_cd),
                                        tint = colors.textSecondary,
                                    )
                                }
                                DropdownMenu(
                                    expanded = showOverflowMenu,
                                    onDismissRequest = { showOverflowMenu = false },
                                    containerColor = colors.surfaceHigh,
                                ) {
                                    DropdownMenuItem(
                                        enabled = !playlistMutationInFlight,
                                        text = {
                                            Text(
                                                text = stringResource(R.string.android_library_rename_edit),
                                                style = type.bodySm,
                                                color = colors.textPrimary,
                                            )
                                        },
                                        leadingIcon = {
                                            Icon(
                                                imageVector = Icons.Filled.Edit,
                                                contentDescription = null,
                                                tint = colors.leafText,
                                            )
                                        },
                                        onClick = {
                                            showOverflowMenu = false
                                            showRenameDialog = true
                                        },
                                    )
                                    DropdownMenuItem(
                                        enabled = !playlistMutationInFlight,
                                        text = {
                                            Text(
                                                text = stringResource(R.string.android_library_delete_playlist),
                                                style = type.bodySm,
                                                color = colors.crimsonText,
                                            )
                                        },
                                        leadingIcon = {
                                            Icon(
                                                imageVector = Icons.Filled.DeleteOutline,
                                                contentDescription = null,
                                                tint = colors.crimsonText,
                                            )
                                        },
                                        onClick = {
                                            showOverflowMenu = false
                                            showDeleteConfirm = true
                                        },
                                    )
                                }
                            }
                        }
                    } else if (detail.kind == ContainerKind.ALBUM) {
                        Box {
                            IconButton(
                                onClick = { showOverflowMenu = true },
                                enabled = !state.isLoadingGuard && !state.albumDeleteInFlight,
                                modifier = Modifier.size(48.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Filled.MoreVert,
                                    contentDescription = stringResource(R.string.android_library_album_actions_cd),
                                    tint = colors.textSecondary,
                                )
                            }
                            DropdownMenu(
                                expanded = showOverflowMenu,
                                onDismissRequest = { showOverflowMenu = false },
                                containerColor = colors.surfaceHigh,
                            ) {
                                DropdownMenuItem(
                                    enabled = !state.config.offlineOnly && !state.albumDeleteInFlight,
                                    text = {
                                        Text(
                                            text = stringResource(R.string.android_library_delete_album),
                                            style = type.bodySm,
                                            color = colors.crimsonText,
                                        )
                                    },
                                    leadingIcon = {
                                        Icon(
                                            imageVector = Icons.Filled.DeleteOutline,
                                            contentDescription = null,
                                            tint = colors.crimsonText,
                                        )
                                    },
                                    onClick = {
                                        showOverflowMenu = false
                                        onDeleteAlbum()
                                    },
                                )
                            }
                        }
                    }
                }

                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Button(
                        onClick = onPlayAll,
                        enabled = detail.tracks.isNotEmpty() && !detail.isLoading,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = colors.leafSolid,
                            contentColor = colors.leafInk,
                        ),
                        shape = SoulbeetShapes.full,
                        modifier = Modifier.heightIn(min = 48.dp),
                    ) {
                        Icon(Icons.Filled.PlayArrow, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(
                            text = stringResource(R.string.android_common_play_all),
                            style = type.body,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }

                    OutlinedButton(
                        onClick = onShuffleAll,
                        enabled = detail.tracks.isNotEmpty() && !detail.isLoading,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        modifier = Modifier.heightIn(min = 48.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Shuffle,
                            contentDescription = null,
                            tint = colors.textPrimary,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(6.dp))
                        Text(
                            text = stringResource(R.string.android_common_shuffle),
                            style = type.bodySm,
                            color = colors.textPrimary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }

                    if (detail.pinTarget != null) {
                        OfflineDownloadActionButton(
                            isPinned = detail.isPinned,
                            downloadProgress = downloadProgress,
                            onClick = onTogglePin,
                            downloadedLabel = stringResource(R.string.android_common_downloaded),
                            idleLabel = stringResource(R.string.android_common_download),
                        )
                    }

                    if (detail.kind == ContainerKind.ALBUM && detail.tracks.any { !it.isDiscovery }) {
                        OutlinedButton(
                            onClick = { onShareAlbum(detail) },
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier.heightIn(min = 48.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Share,
                                contentDescription = null,
                                tint = colors.textPrimary,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(Modifier.width(6.dp))
                            Text(
                                text = stringResource(R.string.android_common_share),
                                style = type.bodySm,
                                color = colors.textPrimary,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
            }

            if (detail.isLoading && detail.tracks.isEmpty()) {
                item {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 32.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.5.dp,
                            modifier = Modifier.size(28.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_common_loading_tracks),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
            } else if (detail.tracks.isEmpty()) {
                item {
                    val emptyText = when (detail.kind) {
                        ContainerKind.USER_PLAYLIST, ContainerKind.SMART_PLAYLIST ->
                            stringResource(R.string.android_library_empty_playlist_tracks)
                        ContainerKind.ALBUM -> stringResource(R.string.android_library_empty_album_tracks)
                        ContainerKind.ARTIST -> stringResource(R.string.android_library_empty_artist_tracks)
                    }
                    EmptyLibraryNotice(emptyText)
                }
            } else {
                val isArtistGrouped = detail.kind == ContainerKind.ARTIST &&
                    (detail.artistAlbums.isNotEmpty() || detail.artistTopTracks.isNotEmpty())
                val displayedTracks = if (isArtistGrouped && !showAllArtistTracks && detail.artistTopTracks.isNotEmpty()) {
                    detail.artistTopTracks
                } else {
                    detail.tracks
                }
                if (detail.kind == ContainerKind.ARTIST && detail.artistAlbums.isNotEmpty()) {
                    item(key = "artist_albums_section") {
                        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                            Text(
                                text = stringResource(
                                    R.string.android_library_albums_count_upper,
                                    detail.artistAlbums.size,
                                ),
                                style = type.monoXs,
                                color = colors.textMuted,
                            )
                            LazyRow(
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                items(detail.artistAlbums, key = { "art_al_${it.id}" }) { album ->
                                    Surface(
                                        onClick = { onOpenAlbum?.invoke(album) },
                                        color = colors.surface,
                                        shape = SoulbeetShapes.md,
                                        border = BorderStroke(1.dp, colors.borderSubtle),
                                        modifier = Modifier.width(136.dp),
                                    ) {
                                        Column(
                                            modifier = Modifier.padding(8.dp),
                                            verticalArrangement = Arrangement.spacedBy(6.dp),
                                        ) {
                                            TrackArtwork(
                                                coverArtId = album.coverArtId,
                                                artAuthority = artAuthority,
                                                fallbackTitle = album.name,
                                                size = 120.dp,
                                                shape = SoulbeetShapes.sm,
                                                fallbackKind = ArtworkFallbackKind.ALBUM,
                                            )
                                            Text(
                                                text = album.name,
                                                style = type.bodySm,
                                                color = colors.textPrimary,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            val albumTrackCount = pluralStringResource(
                                                R.plurals.android_plural_tracks,
                                                album.songCount.toInt(),
                                                album.songCount.toInt(),
                                            )
                                            Text(
                                                text = buildString {
                                                    album.year?.let { append("$it · ") }
                                                    append(albumTrackCount)
                                                },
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
                    }
                }

                if (isArtistGrouped) {
                    item(key = "artist_tracks_heading") {
                        Text(
                            text = if (showAllArtistTracks) {
                                stringResource(R.string.android_library_all_tracks_count_upper, detail.tracks.size)
                            } else {
                                stringResource(R.string.android_library_top_tracks_upper)
                            },
                            style = type.monoXs,
                            color = colors.textMuted,
                            modifier = Modifier.padding(top = 6.dp),
                        )
                    }
                }

                itemsIndexed(displayedTracks, key = { idx, t -> "cd_${idx}_${t.id}" }) { idx, track ->
                    val isCached = state.offlineTrackIds.contains(track.id)
                    val removeAction: (() -> Unit)? = when {
                        detail.isStaticUserPlaylist -> {
                            if (playlistMutationInFlight) null else ({ onRemoveFromPlaylist(track) })
                        }
                        detail.isSmartOrSystemPlaylist -> null
                        else -> ({ onRemoveFromLibrary(track) })
                    }
                    val removeLabel = stringResource(
                        if (detail.isStaticUserPlaylist) {
                            R.string.android_library_remove_from_playlist
                        } else {
                            R.string.android_player_remove_library_cd
                        },
                    )
                    val removeIcon = if (detail.isStaticUserPlaylist) {
                        Icons.Rounded.RemoveCircleOutline
                    } else {
                        Icons.Rounded.DeleteOutline
                    }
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
                        onClick = {
                            if (isArtistGrouped && !showAllArtistTracks && onPlayTrackInDetail != null) {
                                onPlayTrackInDetail(track)
                            } else {
                                onPlayIndex(idx)
                            }
                        },
                        onStarClick = { onStarTrack(track) },
                        onRemoveClick = removeAction,
                        removeLabel = removeLabel,
                        removeIcon = removeIcon,
                        onAddToPlaylistClick = { onAddToPlaylist(track) },
                        onShareClick = if (!track.isDiscovery) ({ onShareTrack(track) }) else null,
                        onPlayNextClick = onPlayNextTrack?.let { cb -> { cb(track) } },
                        onAddToQueueClick = onAddTrackToQueue?.let { cb -> { cb(track) } },
                        onStartRadioClick = onStartTrackRadio?.let { cb -> { cb(track) } },
                        onSoundProfileClick = onSoundProfileTrack?.let { cb -> { cb(track) } },
                        onGoToAlbumClick = if (detail.kind != ContainerKind.ALBUM && onGoToTrackAlbum != null && !track.albumId.isNullOrBlank()) {
                            { onGoToTrackAlbum(track) }
                        } else {
                            null
                        },
                        onGoToArtistClick = if (detail.kind != ContainerKind.ARTIST && onGoToTrackArtist != null && !track.artistId.isNullOrBlank()) {
                            { onGoToTrackArtist(track) }
                        } else {
                            null
                        },
                    )
                }

                if (isArtistGrouped && detail.tracks.size > detail.artistTopTracks.size) {
                    item(key = "artist_toggle_all_tracks") {
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(top = 4.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            OutlinedButton(
                                onClick = { showAllArtistTracks = !showAllArtistTracks },
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.borderDefault),
                                modifier = Modifier.heightIn(min = 44.dp),
                            ) {
                                Text(
                                    text = if (showAllArtistTracks) {
                                        stringResource(R.string.android_library_show_top_tracks)
                                    } else {
                                        stringResource(R.string.android_library_show_all_tracks, detail.tracks.size)
                                    },
                                    style = type.bodySm,
                                    color = colors.leafText,
                                )
                            }
                        }
                    }
                }
            }
        }
        UndoNoticeBar(
            notice = state.undoNoticeAt(UndoPlace.Container),
            onUndo = onUndo,
            modifier = Modifier.overEnd().navigationBarsPadding().padding(16.dp),
        )
    }

    if (showRenameDialog && detail.isStaticUserPlaylist) {
        PlaylistFormDialog(
            title = stringResource(R.string.android_library_edit_playlist),
            confirmLabel = stringResource(R.string.android_common_save),
            initialName = detail.title,
            initialComment = detail.comment.orEmpty(),
            isBusy = playlistMutationInFlight,
            onDismiss = { showRenameDialog = false },
            onConfirm = { name, comment ->
                showRenameDialog = false
                onRenamePlaylist(name, comment)
            },
        )
    }

    if (showDeleteConfirm && detail.isStaticUserPlaylist) {
        val deleting = pendingDelete || isDeletingThis
        AlertDialog(
            onDismissRequest = {
                if (!deleting) {
                    showDeleteConfirm = false
                    pendingDelete = false
                    sawDeleteInFlight = false
                }
            },
            containerColor = colors.surfaceHigh,
            title = {
                Text(
                    text = stringResource(R.string.android_library_delete_playlist_q),
                    style = type.titleMd,
                    color = colors.textPrimary,
                )
            },
            text = {
                Text(
                    modifier = Modifier.verticalScroll(rememberScrollState()),
                    text = stringResource(R.string.android_library_delete_playlist_body, detail.title),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            },
            confirmButton = {
                TextButton(
                    onClick = {
                        val started = onDeletePlaylist()
                        if (started) {
                            pendingDelete = true
                        } else {
                            showDeleteConfirm = false
                            pendingDelete = false
                            sawDeleteInFlight = false
                        }
                    },
                    enabled = !playlistMutationInFlight && !deleting,
                ) {
                    if (deleting) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            CircularProgressIndicator(
                                modifier = Modifier.size(14.dp),
                                strokeWidth = 2.dp,
                                color = colors.crimsonText,
                            )
                            Text(stringResource(R.string.android_common_deleting), color = colors.crimsonText)
                        }
                    } else {
                        Text(stringResource(R.string.android_common_delete), color = colors.crimsonText)
                    }
                }
            },
            dismissButton = {
                TextButton(
                    onClick = {
                        showDeleteConfirm = false
                        pendingDelete = false
                        sawDeleteInFlight = false
                    },
                    enabled = !deleting,
                ) {
                    Text(
                        text = stringResource(R.string.android_common_cancel),
                        color = if (deleting) colors.textDisabled else colors.textSecondary,
                    )
                }
            },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun StarredActionBar(
    trackCount: Int,
    onPlayAll: () -> Unit,
    onShuffle: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val locale = java.util.Locale.getDefault()
    val formattedCount = remember(trackCount, locale) {
        NumberFormat.getIntegerInstance(locale).format(trackCount)
    }
    val countText = pluralStringResource(
        R.plurals.android_plural_formatted_tracks,
        trackCount,
        formattedCount,
    )
    FlowRow(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = countText,
            style = type.monoXs,
            color = colors.textMuted,
            modifier = Modifier
                .align(Alignment.CenterVertically)
                .padding(end = 8.dp),
        )
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Button(
                onClick = onPlayAll,
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.leafSolid,
                    contentColor = colors.leafInk,
                ),
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 8.dp),
                shape = SoulbeetShapes.full,
            ) {
                Icon(
                    imageVector = Icons.Filled.PlayArrow,
                    contentDescription = null,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(4.dp))
                Text(
                    text = stringResource(R.string.android_common_play_all),
                    style = type.bodySm,
                    maxLines = 1,
                    softWrap = false,
                )
            }
            OutlinedButton(
                onClick = onShuffle,
                border = BorderStroke(1.dp, colors.borderDefault),
                contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
                shape = SoulbeetShapes.full,
            ) {
                Icon(
                    imageVector = Icons.Filled.Shuffle,
                    contentDescription = null,
                    tint = colors.textPrimary,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(4.dp))
                Text(
                    text = stringResource(R.string.android_common_shuffle),
                    style = type.bodySm,
                    color = colors.textPrimary,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}
