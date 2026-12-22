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
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import coil.compose.AsyncImage
import org.soulbeet.app.AppTab
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.ImportFailure
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.SheetContent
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
    playlistImport: PlaylistImportActions,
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
        if (state.review != null || state.isEditingLink || (state.isResolving && state.readsPlaylist)) {
            SheetContent { PlaylistImportContent(state, playlistImport, onDismiss) }
            return@ModalBottomSheet
        }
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
                                text = if (state.isOfflineError) {
                                    stringResource(R.string.playlists_review_offline)
                                } else {
                                    linkFailureLine(state.linkFailure ?: ImportFailure.OTHER)
                                },
                                style = type.bodySm,
                                color = if (state.isOfflineError) colors.gold else colors.textSecondary,
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }

                    val wrongLink = state.linkFailure?.isLinkWrong == true
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Button(
                            onClick = if (wrongLink) playlistImport.editLink else onRetry,
                            colors = ButtonDefaults.buttonColors(
                                containerColor = colors.leafSolid,
                                contentColor = colors.leafInk,
                            ),
                            shape = SoulbeetShapes.full,
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 48.dp),
                        ) {
                            Text(
                                text = stringResource(
                                    if (wrongLink) R.string.share_capture_edit_link else R.string.android_common_try_again,
                                ),
                                style = type.body,
                            )
                        }
                        if (state.fallbackSearchQuery.isNotBlank()) {
                            OutlinedButton(
                                onClick = { onSearchFallback(state.fallbackSearchQuery) },
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.borderDefault),
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .heightIn(min = 48.dp),
                            ) {
                                Icon(
                                    imageVector = AppTab.SEARCH.tabIcon(),
                                    contentDescription = null,
                                    tint = colors.textPrimary,
                                    modifier = Modifier.size(18.dp),
                                )
                                Spacer(Modifier.width(8.dp))
                                Text(
                                    text = stringResource(R.string.android_share_search_in_soulbeet),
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
