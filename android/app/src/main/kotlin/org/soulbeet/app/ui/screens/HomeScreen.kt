package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.CalendarMonth
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Pause
import androidx.compose.ui.platform.LocalDensity
import org.soulbeet.app.isCurrent
import org.soulbeet.app.data.FormattingUtils
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Schedule
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.QuickResumeItem
import org.soulbeet.app.R
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.partitionDiscoverMixes
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.LibraryRefreshBox
import org.soulbeet.app.ui.components.DailyMixSleeveCard
import org.soulbeet.app.ui.components.MixSleeveCard
import org.soulbeet.app.ui.components.MixSleeveLayout
import org.soulbeet.app.ui.components.OfflineDot
import org.soulbeet.app.ui.components.PlaylistArtwork
import org.soulbeet.app.ui.components.SlimSeasonalHeroStrip
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.app.ui.components.songRow
import org.soulbeet.app.ui.components.tabIcon
import org.soulbeet.app.ui.components.tabListPadding
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HomeScreen(
    state: AppUiState,
    artAuthority: String,
    bottomContentPadding: PaddingValues,
    onResumeItem: (QuickResumeItem) -> Unit,
    onOpenMix: (ContextualMixUi) -> Unit,
    onPlayMix: (ContextualMixUi) -> Unit,
    onOpenTriage: () -> Unit,
    onOpenPlaylist: (FfiPlaylist) -> Unit,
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
    onTriggerSync: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sections = remember(state.contextualMixes) {
        partitionDiscoverMixes(state.contextualMixes)
    }
    val slid = slidSongs(state.recentTracks)

    val listPadding = bottomContentPadding.tabListPadding()
    LibraryRefreshBox(
        isRefreshing = state.isSyncing,
        libraryOpenFailed = state.libraryOpenFailed,
        onRefresh = onTriggerSync,
        errorBottomPadding = listPadding.calculateBottomPadding(),
        modifier = modifier.fillMaxSize(),
    ) {
        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = listPadding,
            verticalArrangement = Arrangement.spacedBy(24.dp),
        ) {
            item(key = "quick_resume") {
                if (state.quickResume.isNotEmpty()) {
                    Column(
                        modifier = Modifier.animateItem(),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_home_jump_back_in),
                            style = type.titleMd,
                            color = colors.textPrimary,
                        )
                        BoxWithConstraints(Modifier.fillMaxWidth()) {
                            val scale = LocalDensity.current.fontScale.coerceAtLeast(1f)
                            val columns = (maxWidth / (254.dp * scale)).toInt().coerceIn(1, 3)
                            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                state.quickResume.chunked(columns).forEach { row ->
                                    Row(
                                        modifier = Modifier.fillMaxWidth(),
                                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                                    ) {
                                        row.forEach { item ->
                                            QuickResumeTile(
                                                item = item,
                                                artAuthority = artAuthority,
                                                isActive = item.isCurrent(state) && state.playback.isPlaying,
                                                onClick = { onResumeItem(item) },
                                                modifier = Modifier.weight(1f),
                                            )
                                        }
                                        repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 2. Slim Seasonal Spotlight Strip (only when seasonal mix exists)
            sections.seasonalHero?.let { hero ->
                item(key = "seasonal_hero_${hero.slug}") {
                    SlimSeasonalHeroStrip(
                        mix = hero,
                        isActive = isActiveMixSlug(state.activePlayingMixSlug, hero.slug),
                        onOpenDetail = { onOpenMix(hero) },
                        onPlay = { onPlayMix(hero) },
                        modifier = Modifier.animateItem(),
                    )
                }
            }

            // 3. Compact 1-Line Pending Discovery Triage Banner (when pending > 0)
            if (state.pendingDiscoveryCount > 0) {
                item(key = "triage_banner") {
                    Surface(
                        onClick = onOpenTriage,
                        color = colors.accentSurface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
                        modifier = Modifier
                            .animateItem()
                            .fillMaxWidth()
                            .heightIn(min = 52.dp),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Icon(
                                imageVector = AppTab.DISCOVER.tabIcon(),
                                contentDescription = null,
                                tint = colors.accentText,
                                modifier = Modifier.size(18.dp),
                            )
                            Text(
                                text = pluralStringResource(
                                    R.plurals.android_plural_home_discovery_review,
                                    state.pendingDiscoveryCount,
                                    state.pendingDiscoveryCount,
                                ),
                                style = type.bodySm,
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            Icon(
                                imageVector = Icons.AutoMirrored.Filled.ArrowForward,
                                contentDescription = stringResource(R.string.android_home_open_discover_cd),
                                tint = colors.accentText,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }
            }

            // 4. Compact Right Now (max 3 active non-island, non-vault moments)
            if (sections.topRightNowMoments.isNotEmpty()) {
                item(key = "home_right_now") {
                    Column(
                        modifier = Modifier
                            .animateItem()
                            .fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = stringResource(R.string.android_home_right_now),
                                style = type.titleMd,
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            Text(
                                text = stringResource(R.string.android_home_live_moments),
                                style = type.monoXs,
                                color = colors.textMuted,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                        LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            itemsIndexed(
                                sections.topRightNowMoments,
                                key = { idx, mix -> "home_rn_${idx}_${mix.slug}" },
                            ) { _, mix ->
                                MixSleeveCard(
                                    mix = mix,
                                    layout = MixSleeveLayout.WIDE,
                                    isActive = isActiveMixSlug(state.activePlayingMixSlug, mix.slug),
                                    onOpenDetail = { onOpenMix(mix) },
                                    onPlayClick = { onPlayMix(mix) },
                                )
                            }
                        }
                    }
                }
            }

            // 5. Compact Daily Mixes Preview Row (Core daily mixes only, silently omitted when empty)
            if (sections.coreDailyMixes.isNotEmpty()) {
                item(key = "home_daily_mixes") {
                    Column(
                        modifier = Modifier
                            .animateItem()
                            .fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                text = stringResource(R.string.android_home_daily_mixes),
                                style = type.titleMd,
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f),
                            )
                            Text(
                                text = stringResource(R.string.android_home_your_sound_upper),
                                style = type.monoXs,
                                color = colors.textMuted,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                        LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            itemsIndexed(
                                sections.coreDailyMixes,
                                key = { idx, mix -> "home_dm_${idx}_${mix.slug}" },
                            ) { _, mix ->
                                DailyMixSleeveCard(
                                    mix = mix,
                                    isActive = isActiveMixSlug(state.activePlayingMixSlug, mix.slug),
                                    onOpenDetail = { onOpenMix(mix) },
                                    onPlayClick = { onPlayMix(mix) },
                                )
                            }
                        }
                    }
                }
            }

            // 6. Your Playlists Shelf (focused on user playlists; falls back to remaining mixes once discovery metadata is resolved)
            val allowMixFallback = state.hasLoadedDiscoveryMeta || state.config.offlineOnly
            val homeShelfPlaylists = state.userPlaylists.ifEmpty {
                if (allowMixFallback) state.homeFallbackMixPlaylists else emptyList()
            }
            if (homeShelfPlaylists.isNotEmpty()) {
                val isMixFallback = state.userPlaylists.isEmpty()
                item(key = "playlists_shelf") {
                    Column(
                        modifier = Modifier.animateItem(),
                        verticalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text(
                            text = if (isMixFallback) {
                                stringResource(R.string.android_home_discovery_mixes)
                            } else {
                                stringResource(R.string.android_home_your_playlists)
                            },
                            style = type.titleMd,
                            color = colors.textPrimary,
                        )
                        LazyRow(
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            items(homeShelfPlaylists.take(12), key = { it.id }) { pl ->
                                val pinned = state.pinnedTargets.any { it.target == FfiPinTarget.Playlist(pl.id) }
                                val isSmartMix = pl.kind != "user" || pl.isSmart
                                Surface(
                                    onClick = { onOpenPlaylist(pl) },
                                    color = colors.surface,
                                    shape = SoulbeetShapes.md,
                                    border = BorderStroke(1.dp, colors.borderSubtle),
                                    modifier = Modifier.width(148.dp),
                                ) {
                                    Column(
                                        modifier = Modifier.padding(10.dp),
                                        verticalArrangement = Arrangement.spacedBy(8.dp),
                                    ) {
                                        val isPlaylistActive = pl.id == state.activePlayingPlaylistId ||
                                            isActiveMixSlug(
                                                state.activePlayingMixSlug,
                                                resolvePlaylistSleeveSlug(pl.name, pl.slug, pl.kind),
                                            )
                                        PlaylistArtwork(
                                            name = pl.name,
                                            coverArtId = pl.coverArtId,
                                            artAuthority = artAuthority,
                                            size = 128.dp,
                                            slug = pl.slug,
                                            kind = pl.kind,
                                            shape = SoulbeetShapes.sm,
                                            isActive = isPlaylistActive,
                                        )
                                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                            Row(
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                            ) {
                                                Text(
                                                    text = pl.name,
                                                    style = type.body,
                                                    color = colors.textPrimary,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.weight(1f, fill = false),
                                                )
                                                if (pinned) OfflineDot()
                                            }
                                            Row(
                                                verticalAlignment = Alignment.CenterVertically,
                                                horizontalArrangement = Arrangement.spacedBy(6.dp),
                                            ) {
                                                val countInt = pl.songCount.toInt()
                                                Text(
                                                    text = pluralStringResource(R.plurals.android_plural_tracks, countInt, countInt),
                                                    style = type.monoSm,
                                                    color = colors.textMuted,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.weight(1f, fill = false),
                                                )
                                                if (isSmartMix) {
                                                    val (tagLabel, tagIcon, tagColor) = when (pl.kind) {
                                                        "seasonal" -> Triple(stringResource(R.string.android_mix_badge_seasonal), Icons.Filled.CalendarMonth, colors.gold)
                                                        "moment" -> Triple(stringResource(R.string.android_mix_badge_moment), Icons.Filled.Schedule, colors.leafText)
                                                        "discovery" -> Triple(stringResource(R.string.android_mix_badge_rolling), AppTab.DISCOVER.tabIcon(), colors.accentText)
                                                        else -> Triple(stringResource(R.string.android_mix_badge_smart), Icons.Filled.AutoAwesome, colors.accentText)
                                                    }
                                                    Row(
                                                        verticalAlignment = Alignment.CenterVertically,
                                                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                                                    ) {
                                                        Icon(
                                                            imageVector = tagIcon,
                                                            contentDescription = null,
                                                            tint = tagColor,
                                                            modifier = Modifier.size(11.dp),
                                                        )
                                                        Text(
                                                            text = tagLabel,
                                                            style = type.monoXs,
                                                            color = tagColor,
                                                            maxLines = 1,
                                                            softWrap = false,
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
                }
            }

            // 7. Recent & Starred Tracks
            if (state.recentTracks.isNotEmpty()) {
                item(key = "recent_header") {
                    Text(
                        text = stringResource(R.string.android_home_quick_play),
                        style = type.titleMd,
                        color = colors.textPrimary,
                        modifier = Modifier.animateItem(),
                    )
                }
                itemsIndexed(state.recentTracks, key = { _, t -> "recent_${t.id}" }) { index, track ->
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
                        modifier = Modifier.animateItem()
                            .songRow(gap = 24.dp, last = index == state.recentTracks.lastIndex)
                            .passedOver(track.id in slid),
                    )
                }
            }

            // Loading / syncing / empty state when there are no items yet
            val hasNoHomeContent = state.quickResume.isEmpty() &&
                sections.seasonalHero == null &&
                state.pendingDiscoveryCount == 0 &&
                sections.topRightNowMoments.isEmpty() &&
                sections.coreDailyMixes.isEmpty() &&
                homeShelfPlaylists.isEmpty() &&
                state.recentTracks.isEmpty()
            if (hasNoHomeContent) {
                val canShowEmptyStudio = state.hasLoadedLibrarySnapshot &&
                    !state.isCompletingInitialSync &&
                    !state.isSyncing
                if (!canShowEmptyStudio) {
                    item(key = "home_loading") {
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.lg,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                            modifier = Modifier.animateItem(),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(24.dp),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                CircularProgressIndicator(
                                    color = colors.leafSolid,
                                    strokeWidth = 2.dp,
                                    modifier = Modifier.size(24.dp),
                                )
                                Text(
                                    text = if (state.isCompletingInitialSync || state.isSyncing) {
                                        stringResource(R.string.android_home_syncing_library)
                                    } else {
                                        stringResource(R.string.android_home_loading_studio)
                                    },
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                )
                                Text(
                                    text = stringResource(R.string.android_home_loading_sub),
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                )
                            }
                        }
                    }
                } else {
                    item(key = "home_empty") {
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.lg,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                            modifier = Modifier.animateItem(),
                        ) {
                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(24.dp),
                                horizontalAlignment = Alignment.CenterHorizontally,
                                verticalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                Text(
                                    text = stringResource(R.string.android_home_empty_title),
                                    style = type.titleMd,
                                    color = colors.textPrimary,
                                )
                                Text(
                                    text = stringResource(R.string.android_home_empty_body),
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                )
                                TextButton(
                                    onClick = onTriggerSync,
                                    modifier = Modifier.heightIn(min = 48.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Filled.Refresh,
                                        contentDescription = null,
                                        tint = colors.leafText,
                                    )
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text(
                                        text = stringResource(R.string.android_home_sync_now_cta),
                                        style = type.body,
                                        color = colors.leafText,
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
private fun QuickResumeTile(
    item: QuickResumeItem,
    artAuthority: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    isActive: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        onClick = onClick,
        color = colors.surface,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier.heightIn(min = 64.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val tileArtShape = RoundedCornerShape(8.dp)
            if (item.isPlaylist) {
                PlaylistArtwork(
                    name = item.title,
                    coverArtId = item.coverArtId,
                    artAuthority = artAuthority,
                    size = 48.dp,
                    slug = item.playlistSlug,
                    kind = item.playlistKind,
                    shape = tileArtShape,
                    showBorder = false,
                    isActive = isActive,
                )
            } else {
                TrackArtwork(
                    coverArtId = item.coverArtId,
                    artAuthority = artAuthority,
                    fallbackTitle = item.title,
                    size = 48.dp,
                    shape = tileArtShape,
                    showBorder = false,
                    fallbackKind = ArtworkFallbackKind.ALBUM,
                )
            }
            Column(
                modifier = Modifier
                    .weight(1f)
                    .padding(horizontal = 10.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = item.title,
                        style = type.bodySm,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (item.isOfflineReady) OfflineDot()
                }
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        text = item.subtitle,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (item.positionMs > 0) {
                        Text(
                            text = FormattingUtils.formatDurationMs(item.positionMs),
                            style = type.monoXs,
                            color = colors.leafText,
                            maxLines = 1,
                        )
                    }
                }
                if (item.positionMs > 0 && item.durationMs > 0) {
                    val progress = (item.positionMs.toFloat() / item.durationMs).coerceIn(0f, 1f)
                    Box(Modifier.fillMaxWidth().height(3.dp).background(colors.borderSubtle)) {
                        Box(Modifier.fillMaxWidth(progress).height(3.dp).background(colors.leafSolid))
                    }
                }
            }
            Box(
                modifier = Modifier.size(32.dp).background(
                    if (isActive) colors.leafSolid else colors.leafSurface,
                    RoundedCornerShape(50),
                ),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = if (isActive) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                    contentDescription = stringResource(
                        if (isActive) R.string.android_player_pause_cd else R.string.android_common_play,
                    ),
                    tint = if (isActive) colors.leafInk else colors.leafText,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}
