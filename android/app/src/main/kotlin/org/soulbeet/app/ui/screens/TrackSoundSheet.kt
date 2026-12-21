package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.GraphicEq
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.Radio
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.rounded.QueuePlayNext
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.SimilarLibraryTrackUi
import org.soulbeet.app.data.TrackSoundProfileUi
import org.soulbeet.app.data.TrackSoundSeedUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.OfflineDot
import org.soulbeet.app.ui.components.TrackArtwork

/**
 * Bottom sheet showing warm, human-translated Sound Profile traits (5-bar Energy meter,
 * Pace BPM, Musical Key, Character tags, Styles), Signal Chain telemetry when opened from
 * Now Playing, and interactive "Sounds Like This" tracks with Play, Play Next, and
 * "Drift From Here" (works online and offline via client-core fallback!).
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
fun TrackSoundSheet(
    seed: TrackSoundSeedUi,
    profile: TrackSoundProfileUi?,
    isLoading: Boolean,
    isOfflineFallback: Boolean,
    errorMessage: String?,
    offlineTrackIds: Set<String>,
    isOfflineOnly: Boolean,
    artAuthority: String,
    onDismiss: () -> Unit,
    onDriftFromSeed: (TrackSoundSeedUi, List<SimilarLibraryTrackUi>) -> Unit,
    onPlaySimilarTrack: (SimilarLibraryTrackUi) -> Unit,
    onPlaySimilarNext: (SimilarLibraryTrackUi) -> Unit,
    onDriftFromSimilarTrack: (SimilarLibraryTrackUi) -> Unit,
    notice: UiNotice? = null,
    onDismissNotice: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            // Sheet Header
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.GraphicEq,
                    contentDescription = null,
                    tint = colors.leafText,
                    modifier = Modifier.size(20.dp),
                )
                Text(
                    text = stringResource(R.string.android_track_sound_title),
                    style = type.titleMd,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                IconButton(
                    onClick = onDismiss,
                    modifier = Modifier.size(44.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Close,
                        contentDescription = stringResource(R.string.android_track_sound_close_cd),
                        tint = colors.textSecondary,
                    )
                }
            }

            // Seed Track Card
            Surface(
                color = colors.surface,
                shape = SoulbeetShapes.md,
                border = BorderStroke(1.dp, colors.borderDefault),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(12.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        TrackArtwork(
                            coverArtId = seed.coverArtId ?: seed.songId,
                            artAuthority = artAuthority,
                            fallbackTitle = seed.title,
                            size = 50.dp,
                            shape = SoulbeetShapes.xs,
                        )
                        Column(
                            modifier = Modifier.weight(1f),
                            verticalArrangement = Arrangement.spacedBy(2.dp),
                        ) {
                            Text(
                                text = seed.title,
                                style = type.body.copy(fontWeight = FontWeight.SemiBold),
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = seed.artist,
                                style = type.bodySm,
                                color = colors.textSecondary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (!seed.album.isNullOrBlank()) {
                                Text(
                                    text = seed.album,
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }

                    if (!seed.signalChainSummary.isNullOrBlank()) {
                        HorizontalDivider(color = colors.borderSubtle)
                        Text(
                            text = seed.signalChainSummary,
                            style = type.monoXs,
                            color = colors.textMuted,
                        )
                    }
                }
            }

            if (isOfflineFallback) {
                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.sm,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.CloudOff,
                            contentDescription = null,
                            tint = colors.leafText,
                            modifier = Modifier.size(16.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_track_sound_offline),
                            style = type.bodySm,
                            color = colors.textSecondary,
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }

            if (isLoading) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = 20.dp),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    CircularProgressIndicator(
                        color = colors.leafSolid,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(22.dp),
                    )
                    Spacer(Modifier.width(10.dp))
                    Text(
                        text = stringResource(R.string.android_track_sound_loading),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
            } else if (profile != null) {
                // Sound Traits Card (Energy 5-bar meter, Pace BPM, Musical Key, Character Tags, Styles)
                val hasMetrics = profile.energyLevel != null ||
                    profile.paceBpm != null ||
                    !profile.musicalKey.isNullOrBlank()
                val hasTags = profile.characterTags.isNotEmpty() || profile.styles.isNotEmpty()

                if (hasMetrics || hasTags) {
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            if (hasMetrics) {
                                FlowRow(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                                    verticalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    profile.energyLevel?.let { level ->
                                        EnergyFiveBarMetric(
                                            level = level,
                                            label = profile.energyLabel ?: stringResource(R.string.android_mood_energy_warm),
                                        )
                                    }

                                    profile.paceBpm?.let { bpm ->
                                        SoundMetricBadge(
                                            icon = Icons.Filled.Speed,
                                            title = stringResource(R.string.android_mood_bpm_single, bpm.toString()),
                                            subtitle = profile.paceLabel ?: stringResource(R.string.android_track_sound_tempo),
                                        )
                                    }

                                    profile.musicalKey?.takeIf { it.isNotBlank() }?.let { key ->
                                        SoundMetricBadge(
                                            icon = Icons.Filled.MusicNote,
                                            title = key,
                                            subtitle = stringResource(R.string.android_track_sound_key),
                                        )
                                    }
                                }
                            }

                            if (profile.characterTags.isNotEmpty()) {
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    profile.characterTags.take(4).forEach { tag ->
                                        Surface(
                                            color = colors.leafSurface,
                                            shape = SoulbeetShapes.full,
                                            border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.35f)),
                                        ) {
                                            Text(
                                                text = tag,
                                                style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                                color = colors.leafText,
                                                maxLines = 1,
                                                softWrap = false,
                                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                            )
                                        }
                                    }
                                }
                            }

                            if (profile.styles.isNotEmpty()) {
                                FlowRow(
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    verticalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    profile.styles.take(3).forEach { style ->
                                        Surface(
                                            color = colors.surfaceHigh,
                                            shape = SoulbeetShapes.full,
                                            border = BorderStroke(1.dp, colors.borderDefault),
                                        ) {
                                            Text(
                                                text = style,
                                                style = type.monoXs,
                                                color = colors.textSecondary,
                                                maxLines = 1,
                                                softWrap = false,
                                                modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Drift From Here Primary CTA
                val visibleSimilar = if (isOfflineOnly) {
                    profile.similarTracks.filter { it.songId in offlineTrackIds }
                } else {
                    profile.similarTracks
                }

                val canDrift = !(isOfflineOnly && visibleSimilar.isEmpty())
                Button(
                    onClick = {
                        onDriftFromSeed(seed, visibleSimilar)
                        onDismiss()
                    },
                    enabled = canDrift,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = colors.leafSolid,
                        contentColor = colors.leafInk,
                        disabledContainerColor = colors.surfaceHigh,
                        disabledContentColor = colors.textMuted,
                    ),
                    shape = SoulbeetShapes.full,
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 48.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Radio,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp),
                    )
                    Spacer(Modifier.width(8.dp))
                    Text(
                        text = stringResource(R.string.android_track_sound_drift),
                        style = type.body.copy(fontWeight = FontWeight.Bold),
                        maxLines = 1,
                        softWrap = false,
                    )
                }

                // Sounds Like This list
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = stringResource(R.string.android_track_sound_similar_heading),
                            style = type.body.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                        )
                        Text(
                            text = stringResource(
                                R.string.android_track_sound_in_library_count,
                                visibleSimilar.size,
                            ),
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }

                    if (visibleSimilar.isEmpty()) {
                        Surface(
                            color = colors.surface,
                            shape = SoulbeetShapes.md,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(
                                text = if (isOfflineOnly) {
                                    stringResource(R.string.android_track_sound_no_similar_offline)
                                } else {
                                    stringResource(R.string.android_track_sound_no_similar)
                                },
                                style = type.bodySm,
                                color = colors.textSecondary,
                                modifier = Modifier.padding(14.dp),
                            )
                        }
                    } else {
                        visibleSimilar.forEach { sim ->
                            SimilarTrackRow(
                                track = sim,
                                isOfflineCached = sim.songId in offlineTrackIds,
                                artAuthority = artAuthority,
                                onPlay = {
                                    onPlaySimilarTrack(sim)
                                    onDismiss()
                                },
                                onPlayNext = { onPlaySimilarNext(sim) },
                                onDriftFromTrack = {
                                    onDriftFromSimilarTrack(sim)
                                    onDismiss()
                                },
                            )
                        }
                    }
                }
            } else if (!errorMessage.isNullOrBlank()) {
                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(
                        text = errorMessage,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        modifier = Modifier.padding(14.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun EnergyFiveBarMetric(
    level: Int,
    label: String,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val clamped = level.coerceIn(1, 5)

    Surface(
        color = colors.surfaceHigh,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Row(
                verticalAlignment = Alignment.Bottom,
                horizontalArrangement = Arrangement.spacedBy(3.dp),
                modifier = Modifier.height(16.dp),
            ) {
                for (bar in 1..5) {
                    val active = bar <= clamped
                    val heightDp = (5 + bar * 2).dp
                    Box(
                        modifier = Modifier
                            .width(4.dp)
                            .height(heightDp)
                            .clip(SoulbeetShapes.full)
                            .background(if (active) colors.leafSolid else colors.surfaceHighest),
                    )
                }
                Spacer(Modifier.width(4.dp))
                Text(
                    text = label,
                    style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                    maxLines = 1,
                    softWrap = false,
                )
            }
            Text(
                text = stringResource(R.string.android_track_sound_energy_upper),
                style = type.monoXs,
                color = colors.textMuted,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@Composable
private fun SoundMetricBadge(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    title: String,
    subtitle: String,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surfaceHigh,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = colors.leafText,
                    modifier = Modifier.size(14.dp),
                )
                Text(
                    text = title,
                    style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                    maxLines = 1,
                    softWrap = false,
                )
            }
            Text(
                text = subtitle.uppercase(),
                style = type.monoXs,
                color = colors.textMuted,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

@Composable
private fun SimilarTrackRow(
    track: SimilarLibraryTrackUi,
    isOfflineCached: Boolean,
    artAuthority: String,
    onPlay: () -> Unit,
    onPlayNext: () -> Unit,
    onDriftFromTrack: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .clickable(onClick = onPlay),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 10.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            TrackArtwork(
                coverArtId = track.coverArtId ?: track.songId,
                artAuthority = artAuthority,
                fallbackTitle = track.title,
                size = 44.dp,
                shape = SoulbeetShapes.xs,
            )

            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Text(
                        text = track.title,
                        style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    if (isOfflineCached) {
                        OfflineDot()
                    }
                }
                Text(
                    text = track.artist,
                    style = type.monoXs,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = track.matchReason,
                    style = type.monoXs,
                    color = colors.accentText,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            Row(verticalAlignment = Alignment.CenterVertically) {
                IconButton(
                    onClick = onPlayNext,
                    modifier = Modifier.size(44.dp),
                ) {
                    Icon(
                        imageVector = Icons.Rounded.QueuePlayNext,
                        contentDescription = stringResource(R.string.android_common_play_next_item_cd, track.title),
                        tint = colors.leafText,
                        modifier = Modifier.size(20.dp),
                    )
                }

                IconButton(
                    onClick = onDriftFromTrack,
                    modifier = Modifier.size(44.dp),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Radio,
                        contentDescription = stringResource(R.string.android_track_sound_drift_cd, track.title),
                        tint = colors.accentText,
                        modifier = Modifier.size(19.dp),
                    )
                }
            }
        }
    }
}
