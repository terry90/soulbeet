package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.PlaylistAdd
import androidx.compose.material.icons.automirrored.rounded.PlaylistPlay
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil.compose.AsyncImage
import org.soulbeet.app.AppTab
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.tabIcon

@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun ShareCaptureSheet(
    state: ShareCaptureUiState,
    onDismiss: () -> Unit,
    onRetry: () -> Unit,
    onSearchFallback: (query: String) -> Unit,
    onPlayTrackNow: (ResolvedShareUrlUi.Track) -> Unit,
    onAddOwnedTrackToQueue: (songId: String) -> Unit,
    onAddTrackToLibrary: (ResolvedShareUrlUi.Track) -> Unit,
    onImportCollection: (playlistName: String, ResolvedShareUrlUi.Collection) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .imePadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Text(
                text = stringResource(R.string.android_share_send_to),
                style = type.titleMd,
                color = colors.textPrimary,
            )

            when {
                state.isResolving -> {
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(18.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(14.dp),
                        ) {
                            CircularProgressIndicator(
                                color = colors.leafSolid,
                                strokeWidth = 2.5.dp,
                                modifier = Modifier.size(24.dp),
                            )
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    text = stringResource(R.string.android_share_looking_up),
                                    style = type.body,
                                    color = colors.textPrimary,
                                )
                                Text(
                                    text = state.rawText,
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }

                state.resolved is ResolvedShareUrlUi.Track -> {
                    val track = state.resolved
                    val isOwned = !track.alreadyOwnedSongId.isNullOrBlank()
                    val platformLabel = ShareCaptureController.friendlyPlatformLabel(track.platform)

                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(14.dp),
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(64.dp)
                                    .clip(SoulbeetShapes.sm)
                                    .background(colors.surfaceHigh),
                                contentAlignment = Alignment.Center,
                            ) {
                                if (!track.coverUrl.isNullOrBlank()) {
                                    AsyncImage(
                                        model = track.coverUrl,
                                        contentDescription = track.title,
                                        contentScale = ContentScale.Crop,
                                        modifier = Modifier.size(64.dp),
                                    )
                                } else {
                                    Icon(
                                        imageVector = Icons.Filled.MusicNote,
                                        contentDescription = null,
                                        tint = colors.leafText,
                                        modifier = Modifier.size(28.dp),
                                    )
                                }
                            }

                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(4.dp),
                                ) {
                                    Surface(
                                        color = colors.surfaceHigh,
                                        shape = SoulbeetShapes.full,
                                    ) {
                                        Text(
                                            text = platformLabel,
                                            style = type.monoXs,
                                            color = colors.textSecondary,
                                            maxLines = 1,
                                            softWrap = false,
                                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                        )
                                    }
                                    if (isOwned) {
                                        Surface(
                                            color = colors.leafSurface,
                                            shape = SoulbeetShapes.full,
                                        ) {
                                            Text(
                                                text = stringResource(R.string.android_common_in_your_library),
                                                style = type.monoXs,
                                                color = colors.leafText,
                                                maxLines = 1,
                                                softWrap = false,
                                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                            )
                                        }
                                    }
                                }
                                Text(
                                    text = track.title.ifBlank { stringResource(R.string.android_common_untitled_track) },
                                    style = type.body,
                                    color = colors.textPrimary,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                val unknownArtist = stringResource(R.string.android_common_unknown_artist)
                                Text(
                                    text = buildString {
                                        append(track.artist.ifBlank { unknownArtist })
                                        track.album?.takeIf { it.isNotBlank() }?.let { append(" · $it") }
                                        track.durationSecs?.takeIf { it > 0L }?.let {
                                            append(" · ${FormattingUtils.formatDurationSecs(it)}")
                                        }
                                    },
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }

                    if (!state.errorMessage.isNullOrBlank()) {
                        ErrorBanner(state.errorMessage)
                    }

                    Button(
                        onClick = { onPlayTrackNow(track) },
                        enabled = !state.isSubmittingAction,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = colors.leafSolid,
                            contentColor = colors.leafInk,
                        ),
                        shape = SoulbeetShapes.full,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 52.dp),
                    ) {
                        if (state.isSubmittingAction) {
                            CircularProgressIndicator(
                                color = colors.leafInk,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(Modifier.width(8.dp))
                            Text(
                                state.actionStatusMessage ?: stringResource(R.string.android_share_starting_playback),
                                style = type.body,
                            )
                        } else {
                            Icon(Icons.Filled.PlayArrow, contentDescription = null, modifier = Modifier.size(20.dp))
                            Spacer(Modifier.width(8.dp))
                            Text(stringResource(R.string.android_common_play_now), style = type.body)
                        }
                    }

                    OutlinedButton(
                        onClick = {
                            val ownedId = track.alreadyOwnedSongId
                            if (!ownedId.isNullOrBlank()) {
                                onAddOwnedTrackToQueue(ownedId)
                            } else {
                                onAddTrackToLibrary(track)
                            }
                        },
                        enabled = !state.isSubmittingAction,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp),
                    ) {
                        Icon(
                            imageVector = if (isOwned) {
                                Icons.AutoMirrored.Rounded.PlaylistPlay
                            } else {
                                Icons.Filled.CloudDownload
                            },
                            contentDescription = null,
                            tint = colors.textPrimary,
                            modifier = Modifier.size(18.dp),
                        )
                        Spacer(Modifier.width(8.dp))
                        Text(
                            text = if (isOwned) {
                                stringResource(R.string.android_common_add_to_queue)
                            } else {
                                stringResource(R.string.android_share_add_to_library)
                            },
                            style = type.bodySm,
                            color = colors.textPrimary,
                        )
                    }
                }

                state.resolved is ResolvedShareUrlUi.Collection -> {
                    val collection = state.resolved
                    val platformLabel = ShareCaptureController.friendlyPlatformLabel(collection.platform)
                    var editableName by remember(collection.sourceUrl) {
                        mutableStateOf(collection.title)
                    }
                    val fieldColors = OutlinedTextFieldDefaults.colors(
                        focusedBorderColor = colors.leafSolid,
                        unfocusedBorderColor = colors.borderDefault,
                        focusedTextColor = colors.textPrimary,
                        unfocusedTextColor = colors.textPrimary,
                        focusedContainerColor = colors.surfaceLow,
                        unfocusedContainerColor = colors.surfaceLow,
                        focusedLabelColor = colors.leafText,
                        unfocusedLabelColor = colors.textMuted,
                        cursorColor = colors.leafSolid,
                    )

                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Surface(
                                    color = colors.surfaceHigh,
                                    shape = SoulbeetShapes.full,
                                ) {
                                    Text(
                                        text = platformLabel,
                                        style = type.monoXs,
                                        color = colors.textSecondary,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                    )
                                }
                                Surface(
                                    color = colors.accentSurface,
                                    shape = SoulbeetShapes.full,
                                ) {
                                    Text(
                                        text = if (collection.collectionKind == "album") {
                                            stringResource(R.string.android_share_kind_album)
                                        } else {
                                            stringResource(R.string.android_share_kind_playlist)
                                        },
                                        style = type.monoXs,
                                        color = colors.accentText,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 2.dp),
                                    )
                                }
                            }
                            Text(
                                text = collection.title,
                                style = type.titleMd,
                                color = colors.textPrimary,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val totalTracksLabel = pluralStringResource(
                                R.plurals.android_plural_tracks,
                                collection.tracks.size,
                                collection.tracks.size,
                            )
                            Text(
                                text = stringResource(
                                    R.string.android_share_collection_stats,
                                    totalTracksLabel,
                                    collection.inLibraryCount.toString(),
                                    collection.toDownloadCount.toString(),
                                ),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                            if (!collection.truncatedNote.isNullOrBlank()) {
                                Text(
                                    text = collection.truncatedNote,
                                    style = type.bodySm,
                                    color = colors.gold,
                                )
                            }

                            if (collection.tracks.isNotEmpty()) {
                                Column(
                                    verticalArrangement = Arrangement.spacedBy(4.dp),
                                    modifier = Modifier.padding(top = 4.dp),
                                ) {
                                    collection.tracks.take(4).forEach { item ->
                                        Text(
                                            text = "${item.artist} - ${item.title}",
                                            style = type.bodySm,
                                            color = colors.textMuted,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                    if (collection.tracks.size > 4) {
                                        val extraCount = collection.tracks.size - 4
                                        Text(
                                            text = pluralStringResource(
                                                R.plurals.android_plural_more_tracks,
                                                extraCount,
                                                extraCount,
                                            ),
                                            style = type.monoXs,
                                            color = colors.textMuted,
                                        )
                                    }
                                }
                            }
                        }
                    }

                    OutlinedTextField(
                        value = editableName,
                        onValueChange = { editableName = it },
                        label = { Text(stringResource(R.string.android_common_playlist_name)) },
                        singleLine = true,
                        colors = fieldColors,
                        shape = SoulbeetShapes.sm,
                        modifier = Modifier.fillMaxWidth(),
                    )

                    if (!state.errorMessage.isNullOrBlank()) {
                        ErrorBanner(state.errorMessage)
                    }

                    Button(
                        onClick = { onImportCollection(editableName, collection) },
                        enabled = !state.isSubmittingAction && collection.tracks.isNotEmpty(),
                        colors = ButtonDefaults.buttonColors(
                            containerColor = colors.leafSolid,
                            contentColor = colors.leafInk,
                        ),
                        shape = SoulbeetShapes.full,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 52.dp),
                    ) {
                        if (state.isSubmittingAction) {
                            CircularProgressIndicator(
                                color = colors.leafInk,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(18.dp),
                            )
                            Spacer(Modifier.width(8.dp))
                            Text(
                                state.actionStatusMessage ?: stringResource(R.string.android_share_importing),
                                style = type.body,
                            )
                        } else {
                            Icon(
                                imageVector = Icons.AutoMirrored.Rounded.PlaylistAdd,
                                contentDescription = null,
                                modifier = Modifier.size(20.dp),
                            )
                            Spacer(Modifier.width(8.dp))
                            Text(stringResource(R.string.android_share_import_playlist), style = type.body)
                        }
                    }
                }

                else -> {
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                            verticalAlignment = Alignment.Top,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            if (state.isOfflineError) {
                                Icon(
                                    imageVector = Icons.Filled.CloudOff,
                                    contentDescription = null,
                                    tint = colors.gold,
                                    modifier = Modifier.size(22.dp),
                                )
                            }
                            Text(
                                text = state.errorMessage
                                    ?: stringResource(R.string.android_share_unsupported_link),
                                style = type.bodySm,
                                color = if (state.isOfflineError) colors.gold else colors.textSecondary,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }

                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Button(
                            onClick = { onSearchFallback(state.fallbackSearchQuery) },
                            colors = ButtonDefaults.buttonColors(
                                containerColor = colors.leafSolid,
                                contentColor = colors.leafInk,
                            ),
                            shape = SoulbeetShapes.full,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 52.dp),
                        ) {
                            Icon(AppTab.SEARCH.tabIcon(), contentDescription = null, modifier = Modifier.size(18.dp))
                            Spacer(Modifier.width(8.dp))
                            Text(
                                text = stringResource(R.string.android_share_search_in_soulbeet),
                                style = type.body,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        OutlinedButton(
                            onClick = onRetry,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderDefault),
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(R.string.android_common_retry),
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
}

@Composable
private fun ErrorBanner(message: String) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.crimsonSurface,
        shape = SoulbeetShapes.sm,
    ) {
        Text(
            text = message,
            style = type.bodySm,
            color = colors.crimsonText,
            modifier = Modifier
                .fillMaxWidth()
                .padding(12.dp),
        )
    }
}
