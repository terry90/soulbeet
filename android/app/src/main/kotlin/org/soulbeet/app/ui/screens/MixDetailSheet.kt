package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.PlaylistAdd
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MixDetailUi
import org.soulbeet.app.PlaylistAddition
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.R
import org.soulbeet.app.ui.components.roomForSongs
import org.soulbeet.app.UiNotice
import org.soulbeet.app.ui.components.CollectionActions
import org.soulbeet.app.ui.components.DotsMenu
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.OfflineCircle
import org.soulbeet.app.ui.components.OfflineRemovalEntry
import org.soulbeet.app.ui.components.SheetList
import org.soulbeet.app.ui.components.sheetSection
import org.soulbeet.app.ui.components.songRow
import org.soulbeet.app.ui.localizedCompactPreparationPillLabel
import org.soulbeet.app.ui.localizedMixSleeveMeta
import org.soulbeet.app.ui.localizedMixSleeveTag
import org.soulbeet.app.ui.localizedMixTitle
import org.soulbeet.app.ui.localizedPreparationStatusLabel
import org.soulbeet.app.ui.localizedShortLabel
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.MixSleeveBackdrop
import org.soulbeet.app.ui.components.PlaylistArtwork
import org.soulbeet.app.ui.components.forPlaylist
import org.soulbeet.app.ui.components.playlistHint
import org.soulbeet.app.ui.components.PreparingPulseDot
import org.soulbeet.app.ui.components.PreparingStatusChip
import org.soulbeet.app.ui.components.TextFieldDialogProperties
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.app.ui.components.mixSleeveSpecFor
import org.soulbeet.app.ui.components.offlineProgress
import org.soulbeet.app.ui.components.rememberTakesPress
import org.soulbeet.app.ui.components.textFieldDialogWidth
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack

/**
 * Full Mix Detail bottom sheet showing sleeve header, Play, Shuffle, Pin Offline,
 * optional seasonal Culture Steering pills, and full playable tracklist.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun MixDetailSheet(
    detail: MixDetailUi,
    state: AppUiState,
    artAuthority: String,
    onDismiss: () -> Unit,
    onPlayAll: () -> Unit,
    onShuffle: () -> Unit,
    onPlayIndex: (Int) -> Unit,
    onSteer: (CultureSteeringOption) -> Unit,
    onTogglePin: (FfiPinTarget, String) -> Unit,
    /** Goes on with an offline copy that is not complete. */
    onKeepOffline: (FfiPinTarget, String) -> Unit = { _, _ -> },
    onRemoveOfflineCopy: (FfiPinTarget, String) -> Unit = { _, _ -> },
    onUndo: (key: String) -> Unit = {},
    onRefreshMix: () -> Unit = {},
    onSaveAsPlaylist: (name: String, comment: String?) -> Unit = { _, _ -> },
    onAddToPlaylist: (FfiTrack) -> Unit,
    onShareTrack: (FfiTrack) -> Unit,
    onPlayNextTrack: ((FfiTrack) -> Unit)? = null,
    onAddTrackToQueue: ((FfiTrack) -> Unit)? = null,
    onStartTrackRadio: ((FfiTrack) -> Unit)? = null,
    onSoundProfileTrack: ((FfiTrack) -> Unit)? = null,
    onGoToTrackAlbum: ((FfiTrack) -> Unit)? = null,
    onGoToTrackArtist: ((FfiTrack) -> Unit)? = null,
    notice: UiNotice? = state.notice,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val mix = remember(detail.mix, state.contextualMixes) {
        state.contextualMixes.firstOrNull { it.slug == detail.mix.slug } ?: detail.mix
    }
    val hasTracks = detail.tracks.isNotEmpty()
    val spec = remember(mix.slug) { mixSleeveSpecFor(mix.slug) }
    val mixTitle = mix.localizedMixTitle()
    val tag = localizedMixSleeveTag(mix)
    val metaLine = localizedMixSleeveMeta(mix, compact = false)
    val country = mix.countryCode ?: stringResource(R.string.android_discover_local_short)
    val localPct = mix.localPct
    val pinTarget = remember(mix.navidromePlaylistId, mix.slug) {
        if (!mix.navidromePlaylistId.isNullOrBlank()) {
            FfiPinTarget.Playlist(mix.navidromePlaylistId)
        } else {
            FfiPinTarget.SeasonalPack(mix.slug)
        }
    }
    val isPinned = state.pinnedTargets.any { it.target == pinTarget }
    val downloadProgress =
        offlineProgress(state.pinningTargets[pinTarget], isPinned, detail.tracks, state.offlineTrackIds)
    val copy = "copy ${state.config.account} ${mix.slug}"
    var showSaveDialog by rememberSaveable(copy, key = copy) { mutableStateOf(false) }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        SheetList(rowSpacing = 4.dp, contentKey = mix.slug, undoNotice = state.undoNotice, onUndo = onUndo) {
            sheetSection(spacing = 14.dp) {
                // Mix Sleeve Header Card
                Surface(
                    shape = SoulbeetShapes.lg,
                    color = spec.gradientEnd,
                    border = BorderStroke(1.dp, spec.borderColor),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Box(modifier = Modifier.fillMaxWidth()) {
                        MixSleeveBackdrop(
                            slug = mix.slug,
                            isActive = true,
                            modifier = Modifier.matchParentSize(),
                        )
                        Box(
                            modifier = Modifier
                                .matchParentSize()
                                .background(
                                    Brush.horizontalGradient(
                                        colorStops = arrayOf(
                                            0.0f to colors.canvas.copy(alpha = 0.86f),
                                            0.60f to colors.canvas.copy(alpha = 0.56f),
                                            1.0f to colors.canvas.copy(alpha = 0.18f),
                                        ),
                                    ),
                                ),
                        )
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            FlowRow(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(6.dp),
                            ) {
                                Surface(
                                    color = spec.pillBackground,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, spec.borderColor),
                                    modifier = Modifier.align(Alignment.CenterVertically),
                                ) {
                                    Text(
                                        text = tag,
                                        style = type.monoXs,
                                        color = spec.pillForeground,
                                        maxLines = 1,
                                        softWrap = false,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                    )
                                }
                                if (mix.isPreparing) {
                                    PreparingStatusChip(
                                        label = if (mix.trackCount > 0) {
                                            mix.localizedCompactPreparationPillLabel()
                                                ?: stringResource(R.string.android_mix_prep_preparing)
                                        } else {
                                            mix.localizedPreparationStatusLabel()
                                                ?: stringResource(R.string.android_mix_prep_preparing)
                                        },
                                        isActive = mix.isActivelyPreparing,
                                        isQueued = mix.isQueued,
                                        compact = true,
                                        containerColor = Color(0xCC1E0A33),
                                        modifier = Modifier.align(Alignment.CenterVertically),
                                    )
                                }
                                if (!mix.isPreparing || mix.trackCount > 0) {
                                    Text(
                                        text = metaLine,
                                        style = type.monoXs,
                                        color = colors.textSecondary,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                        modifier = Modifier.align(Alignment.CenterVertically),
                                    )
                                }
                            }
                            Text(
                                text = mixTitle,
                                style = type.titleLg,
                                color = colors.textPrimary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (mix.subtitle.isNotBlank()) {
                                Text(
                                    text = mix.subtitle,
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                    maxLines = 3,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }

                CollectionActions(
                    enabled = hasTracks,
                    onPlay = onPlayAll,
                    onShuffle = onShuffle,
                    offline = {
                        OfflineCircle(
                            kept = isPinned,
                            progress = downloadProgress,
                            enabled = hasTracks || isPinned || downloadProgress != null,
                            onToggle = { onTogglePin(pinTarget, mixTitle) },
                            onRest = { onKeepOffline(pinTarget, mixTitle) },
                        )
                    },
                    dots = {
                        DotsMenu(
                            label = stringResource(R.string.mix_detail_actions_menu_aria),
                            title = mixTitle,
                            circle = true,
                            busy = state.refreshingMixSlug == mix.slug,
                            takesPress = rememberTakesPress(),
                        ) {
                            val online = !state.config.offlineOnly
                            val offline = stringResource(R.string.discover_offline_only_active).takeUnless { online }
                            val empty = stringResource(
                                if (detail.isLoading) R.string.android_mix_loading_tracks else R.string.android_mix_empty_tracks,
                            ).takeUnless { hasTracks }
                            val canSave = detail.tracks.forPlaylist().isNotEmpty()
                            MenuEntry(
                                Icons.Outlined.Refresh, stringResource(R.string.mix_detail_refresh_mix),
                                onRefreshMix, hint = offline, enabled = online,
                            )
                            MenuEntry(
                                Icons.AutoMirrored.Rounded.PlaylistAdd, stringResource(R.string.mix_detail_save_as_playlist),
                                { showSaveDialog = true }, hint = offline ?: empty ?: playlistHint(detail.tracks), enabled = online && canSave,
                            )
                            OfflineRemovalEntry(downloadProgress) { onRemoveOfflineCopy(pinTarget, mixTitle) }
                        }
                    },
                )

                // Seasonal Culture Steering Pills
                if (mix.kind == "seasonal" || localPct != null) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState()),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        CultureSteeringOption.entries.forEach { option ->
                            val selected = mix.steering == option
                            val label = option.localizedShortLabel(country)
                            Surface(
                                onClick = { onSteer(option) },
                                enabled = !state.steeringInFlight,
                                color = if (selected) colors.accentSurface else colors.surfaceHigh,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(
                                    1.dp,
                                    if (selected) colors.accentText.copy(alpha = 0.5f) else colors.borderSubtle,
                                ),
                                modifier = Modifier.heightIn(min = 48.dp),
                            ) {
                                Box(
                                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 12.dp),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    Text(
                                        text = label,
                                        style = type.monoXs,
                                        color = if (selected) colors.accentText else colors.textSecondary,
                                        maxLines = 1,
                                        softWrap = false,
                                    )
                                }
                            }
                        }
                    }
                }

                HorizontalDivider(color = colors.borderSubtle)
            }

            when {
                detail.isLoading -> item {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .roomForSongs(mix.trackCount)
                            .padding(vertical = 28.dp),
                        horizontalArrangement = Arrangement.Center,
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(20.dp),
                        )
                        Spacer(Modifier.width(10.dp))
                        Text(
                            text = stringResource(R.string.android_mix_loading_tracks),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                detail.error != null -> item {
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

                detail.tracks.isEmpty() && mix.isPreparing -> item {
                    MixPreparingStatusCard(mix = mix)
                }

                detail.tracks.isEmpty() -> item {
                    Text(
                        text = stringResource(R.string.android_mix_empty_tracks),
                        style = type.bodySm,
                        color = colors.textMuted,
                        modifier = Modifier.padding(vertical = 16.dp),
                    )
                }
                else -> {
                    itemsIndexed(detail.tracks, key = { idx, t -> "md_${idx}_${t.id}" }) { idx, track ->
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
                            song = DecisionSong.of(track),
                            userRating = track.userRating.toInt(),
                            onClick = { onPlayIndex(idx) },
                            onAddToPlaylistClick = { onAddToPlaylist(track) },
                            onShareClick = if (!track.isDiscovery) ({ onShareTrack(track) }) else null,
                            onPlayNextClick = onPlayNextTrack?.let { cb -> { cb(track) } },
                            onAddToQueueClick = onAddTrackToQueue?.let { cb -> { cb(track) } },
                            onStartRadioClick = onStartTrackRadio?.let { cb -> { cb(track) } },
                            onSoundProfileClick = onSoundProfileTrack?.let { cb -> { cb(track) } },
                            onGoToAlbumClick = if (onGoToTrackAlbum != null && !track.albumId.isNullOrBlank()) ({ onGoToTrackAlbum(track) }) else null,
                            onGoToArtistClick = if (onGoToTrackArtist != null && !track.artistId.isNullOrBlank()) ({ onGoToTrackArtist(track) }) else null,
                            modifier = Modifier.songRow(gap = 4.dp, last = idx == detail.tracks.lastIndex),
                        )
                    }
                }
            }
        }
    }

    if (showSaveDialog) {
        PlaylistFormDialog(
            about = copy,
            title = stringResource(R.string.android_common_new_playlist),
            confirmLabel = stringResource(R.string.android_common_create),
            initialName = mixTitle,
            initialComment = "",
            isBusy = state.playlistMutationInFlight,
            onDismiss = { showSaveDialog = false },
            onConfirm = { name, comment ->
                showSaveDialog = false
                onSaveAsPlaylist(name, comment)
            },
        )
    }
}

@Composable
private fun MixPreparingStatusCard(
    mix: ContextualMixUi,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isActive = mix.isActivelyPreparing
    val isQueued = mix.isQueued
    val cur = mix.preparationCurrent
    val tot = mix.preparationTotal
    val hasDeterminate = isActive && cur != null && tot != null && tot > 0
    val titleLabel = when {
        isActive -> mix.localizedCompactPreparationPillLabel()
            ?: stringResource(R.string.android_mix_preparing_title)
        isQueued -> stringResource(R.string.android_mix_queued_title)
        else -> stringResource(R.string.android_mix_awaiting_title)
    }
    val helperText = when {
        isActive -> stringResource(R.string.android_mix_preparing_body)
        isQueued -> stringResource(R.string.android_mix_queued_body)
        else -> stringResource(R.string.android_mix_awaiting_body)
    }
    val dotColor = if (isActive || isQueued) colors.accentText else colors.textMuted
    val cardBorderColor = if (isActive || isQueued) {
        colors.accentText.copy(alpha = 0.35f)
    } else {
        colors.borderDefault
    }

    Surface(
        modifier = modifier.fillMaxWidth(),
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, cardBorderColor),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                PreparingPulseDot(
                    color = dotColor,
                    size = 8.dp,
                    animate = isActive,
                )
                Text(
                    text = titleLabel,
                    style = type.body,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (hasDeterminate) {
                    Text(
                        text = "$cur/$tot",
                        style = type.monoXs,
                        color = colors.accentText,
                        maxLines = 1,
                        softWrap = false,
                    )
                } else if (isActive) {
                    CircularProgressIndicator(
                        color = colors.accentText,
                        trackColor = colors.surfaceHighest,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(16.dp),
                    )
                }
            }

            if (hasDeterminate) {
                val fraction = (cur!!.toFloat() / tot!!.toFloat()).coerceIn(0f, 1f)
                LinearProgressIndicator(
                    progress = { fraction },
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(4.dp)
                        .clip(SoulbeetShapes.full),
                    color = colors.accentText,
                    trackColor = colors.surfaceHighest,
                )
            } else if (isActive) {
                LinearProgressIndicator(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(4.dp)
                        .clip(SoulbeetShapes.full),
                    color = colors.accentText,
                    trackColor = colors.surfaceHighest,
                )
            }

            Text(
                text = helperText,
                style = type.bodySm,
                color = colors.textSecondary,
            )
        }
    }
}

/**
 * Reusable bottom sheet to add a track to an existing static user playlist or create a new one.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AddToPlaylistSheet(
    songs: PlaylistAddition,
    account: String,
    playlists: List<FfiPlaylist>,
    artAuthority: String,
    isBusy: Boolean,
    onDismiss: () -> Unit,
    onSelectPlaylist: (FfiPlaylist) -> Unit,
    onCreatePlaylistWithTrack: (name: String, comment: String?) -> Unit,
    notice: UiNotice? = null,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val newPlaylist = "new playlist $account ${songs.songIds.hashCode()}"
    var showCreateDialog by rememberSaveable(newPlaylist, key = newPlaylist) { mutableStateOf(false) }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        SheetList(rowSpacing = 6.dp, contentKey = songs) {
            item {
                PlaylistPickerHeader(songs, isBusy, onCreate = { showCreateDialog = true })
            }
            if (playlists.isEmpty()) {
                item {
                    Text(
                        text = stringResource(R.string.android_mix_no_custom_playlists),
                        style = type.bodySm,
                        color = colors.textMuted,
                        modifier = Modifier.padding(vertical = 12.dp),
                    )
                }
            }
            items(playlists, key = { "add_pl_${it.id}" }) { pl ->
                Surface(
                    onClick = { onSelectPlaylist(pl) },
                    enabled = !isBusy,
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 56.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        PlaylistArtwork(
                            name = pl.name,
                            coverArtId = pl.coverArtId,
                            artAuthority = artAuthority,
                            size = 40.dp,
                            slug = pl.slug,
                            kind = pl.kind,
                            shape = SoulbeetShapes.xs,
                        )
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = pl.name,
                                style = type.body,
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val countInt = pl.songCount.toInt()
                            Text(
                                text = pluralStringResource(R.plurals.android_plural_tracks, countInt, countInt),
                                style = type.monoXs,
                                color = colors.textMuted,
                            )
                        }
                    }
                }
            }
        }
    }

    if (showCreateDialog) {
        PlaylistFormDialog(
            about = newPlaylist,
            title = stringResource(R.string.android_common_new_playlist),
            confirmLabel = stringResource(R.string.android_common_create),
            initialName = "",
            initialComment = "",
            isBusy = isBusy,
            onDismiss = { showCreateDialog = false },
            onConfirm = { name, comment ->
                showCreateDialog = false
                onCreatePlaylistWithTrack(name, comment)
            },
        )
    }
}

@Composable
private fun PlaylistPickerHeader(songs: PlaylistAddition, isBusy: Boolean, onCreate: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(
        modifier = Modifier.padding(bottom = 6.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = stringResource(R.string.android_common_add_to_playlist),
                style = type.titleMd,
                color = colors.textPrimary,
            )
            Text(
                text = "${songs.title} · ${songs.artist}",
                style = type.bodySm,
                color = colors.textSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }

        Surface(
            onClick = onCreate,
            enabled = !isBusy,
            color = colors.leafSurface,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.45f)),
            modifier = Modifier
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
                    imageVector = Icons.Filled.Add,
                    contentDescription = null,
                    tint = colors.leafText,
                    modifier = Modifier.size(20.dp),
                )
                Text(
                    text = stringResource(R.string.android_common_new_playlist),
                    style = type.body,
                    color = colors.leafText,
                )
            }
        }
    }
}

/**
 * Reusable dialog for creating or renaming/editing a static user playlist.
 */
@Composable
internal fun PlaylistFormDialog(
    /** What the typed words belong to. They are kept when the phone is turned and shown nowhere else. */
    about: String,
    title: String,
    confirmLabel: String,
    initialName: String,
    initialComment: String,
    isBusy: Boolean,
    onDismiss: () -> Unit,
    onConfirm: (name: String, comment: String?) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var name by rememberSaveable(about, key = "$about, name") { mutableStateOf(initialName) }
    var comment by rememberSaveable(about, key = "$about, words") { mutableStateOf(initialComment) }
    val canSubmit = name.trim().isNotEmpty() && !isBusy

    val fieldColors = OutlinedTextFieldDefaults.colors(
        focusedBorderColor = colors.leafSolid,
        unfocusedBorderColor = colors.borderDefault,
        focusedTextColor = colors.textPrimary,
        unfocusedTextColor = colors.textPrimary,
        focusedContainerColor = colors.surface,
        unfocusedContainerColor = colors.surface,
        focusedLabelColor = colors.leafText,
        unfocusedLabelColor = colors.textMuted,
        cursorColor = colors.leafSolid,
    )

    AlertDialog(
        onDismissRequest = onDismiss,
        properties = TextFieldDialogProperties,
        modifier = Modifier.textFieldDialogWidth(),
        containerColor = colors.surfaceHigh,
        title = {
            Text(text = title, style = type.titleMd, color = colors.textPrimary)
        },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it.take(120) },
                    label = { Text(stringResource(R.string.android_common_playlist_name)) },
                    singleLine = true,
                    colors = fieldColors,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = comment,
                    onValueChange = { comment = it.take(300) },
                    label = { Text(stringResource(R.string.android_common_description_optional)) },
                    maxLines = 3,
                    colors = fieldColors,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = { onConfirm(name.trim(), comment.trim().takeIf { it.isNotEmpty() }) },
                enabled = canSubmit,
            ) {
                Text(
                    text = confirmLabel,
                    color = if (canSubmit) colors.leafText else colors.textDisabled,
                )
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.android_common_cancel), color = colors.textSecondary)
            }
        },
    )
}
