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
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.TrendingUp
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.FavoriteEraPortraitUi
import org.soulbeet.app.data.RhythmStatUi
import org.soulbeet.app.data.RisingArtistPortraitUi
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.YourSoundPortraitUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.TrackArtwork
import java.text.NumberFormat
import java.util.Locale

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun YourSoundView(
    vibeState: VibeStudioUiState,
    isOfflineOnly: Boolean,
    artAuthority: String,
    onOpenPlayAMood: () -> Unit,
    onJumpToEra: (FavoriteEraPortraitUi) -> Unit,
    onJumpToStyle: (String) -> Unit,
    onClickRisingArtist: (RisingArtistPortraitUi) -> Unit,
    onRetryLoad: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val portrait = vibeState.portrait

    Column(
        modifier = modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        // Header
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = stringResource(R.string.android_discover_mode_your_sound),
                    style = type.titleMd,
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = stringResource(R.string.android_sound_subtitle),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }
            if (!isOfflineOnly) {
                Surface(
                    onClick = onOpenPlayAMood,
                    color = colors.surfaceHigh,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier.heightIn(min = 44.dp),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Tune,
                            contentDescription = null,
                            tint = colors.leafText,
                            modifier = Modifier.size(15.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_sound_mix_btn),
                            style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
        }

        when {
            (isOfflineOnly || vibeState.portraitOffline) && portrait == null -> {
                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(20.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Icon(
                            imageVector = Icons.Filled.CloudOff,
                            contentDescription = null,
                            tint = colors.textMuted,
                            modifier = Modifier.size(28.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_sound_offline_title),
                            style = type.body.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                        )
                        Text(
                            text = stringResource(R.string.android_sound_offline_body),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
            }

            vibeState.portraitLoading && portrait == null -> {
                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(18.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(20.dp),
                        )
                        Text(
                            text = stringResource(R.string.android_sound_loading),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }
            }

            vibeState.portraitError != null && portrait == null -> {
                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(14.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Text(
                            text = vibeState.portraitError,
                            style = type.bodySm,
                            color = colors.textSecondary,
                            modifier = Modifier.weight(1f),
                        )
                        OutlinedButton(onClick = onRetryLoad) {
                            Text(stringResource(R.string.android_common_retry), style = type.bodySm, color = colors.leafText)
                        }
                    }
                }
            }

            portrait != null -> {
                YourSoundPortraitBody(
                    portrait = portrait,
                    artAuthority = artAuthority,
                    onJumpToEra = onJumpToEra,
                    onJumpToStyle = onJumpToStyle,
                    onClickRisingArtist = onClickRisingArtist,
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun YourSoundPortraitBody(
    portrait: YourSoundPortraitUi,
    artAuthority: String,
    onJumpToEra: (FavoriteEraPortraitUi) -> Unit,
    onJumpToStyle: (String) -> Unit,
    onClickRisingArtist: (RisingArtistPortraitUi) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val numberFmt = NumberFormat.getIntegerInstance(Locale.getDefault())

    // Editorial Lead + Listening Style Balance Meter
    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier.fillMaxWidth(),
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
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = stringResource(R.string.android_sound_listening_style),
                    style = type.body.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                    modifier = Modifier.weight(1f),
                )
                Surface(
                    color = colors.leafSurface,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.4f)),
                ) {
                    Text(
                        text = portrait.listeningStyle.label,
                        style = type.monoXs,
                        color = colors.leafText,
                        maxLines = 1,
                        softWrap = false,
                        modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp),
                    )
                }
            }

            Text(
                text = portrait.soundFeelSummary?.takeIf { it.isNotBlank() }
                    ?: portrait.listeningStyle.editorialSummary,
                style = type.bodySm,
                color = colors.textSecondary,
            )

            // Comfort vs Exploration Dual-Segment Bar
            val comfortPct = portrait.listeningStyle.comfortPct.coerceIn(0, 100)
            val explorePct = portrait.listeningStyle.explorationBalance.coerceIn(0, 100)
            val totalWeight = (comfortPct + explorePct).coerceAtLeast(1)
            val comfortWeight = (comfortPct.toFloat() / totalWeight.toFloat()).coerceIn(0.05f, 0.95f)
            val exploreWeight = (1f - comfortWeight).coerceAtLeast(0.05f)

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(10.dp)
                        .clip(SoulbeetShapes.full)
                        .background(colors.surfaceHighest),
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .weight(comfortWeight)
                            .fillMaxHeight()
                            .background(colors.leafSolid),
                    )
                    Box(
                        modifier = Modifier
                            .weight(exploreWeight)
                            .fillMaxHeight()
                            .background(colors.accentText),
                    )
                }
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_sound_comfort_pct, comfortPct.toString()),
                        style = type.monoXs,
                        color = colors.leafText,
                    )
                    Text(
                        text = stringResource(R.string.android_sound_exploration_pct, explorePct.toString()),
                        style = type.monoXs,
                        color = colors.accentText,
                    )
                }
            }
        }
    }

    // 4 Rhythm Stats in a 2x2 grid
    val stats = portrait.rhythmStats.take(4).ifEmpty {
        listOf(
            RhythmStatUi(stringResource(R.string.android_sound_stat_songs), numberFmt.format(portrait.totalTracks)),
            RhythmStatUi(stringResource(R.string.android_sound_stat_plays), numberFmt.format(portrait.totalPlays)),
            RhythmStatUi(stringResource(R.string.android_sound_stat_favorites), numberFmt.format(portrait.favoritesCount)),
            RhythmStatUi(stringResource(R.string.android_sound_stat_explored), "${portrait.exploredPct}%"),
        )
    }
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        stats.chunked(2).forEach { pair ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                pair.forEach { stat ->
                    Surface(
                        color = colors.surfaceLow,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                        modifier = Modifier.weight(1f),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(3.dp),
                        ) {
                            Text(
                                text = stat.value,
                                style = type.titleMd,
                                color = colors.textPrimary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Text(
                                text = stat.label,
                                style = type.monoXs,
                                color = colors.textMuted,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (!stat.detail.isNullOrBlank()) {
                                Text(
                                    text = stat.detail,
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
                if (pair.size == 1) {
                    Spacer(modifier = Modifier.weight(1f))
                }
            }
        }
    }

    // Rising Artists
    if (portrait.risingArtists.isNotEmpty()) {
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
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = stringResource(R.string.android_sound_rising_artists),
                        style = type.body.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                    )
                    Text(
                        text = stringResource(R.string.android_sound_rising_sub),
                        style = type.bodySm,
                        color = colors.textMuted,
                    )
                }

                portrait.risingArtists.take(5).forEach { artist ->
                    Surface(
                        onClick = { onClickRisingArtist(artist) },
                        color = colors.surfaceLow,
                        shape = SoulbeetShapes.sm,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            TrackArtwork(
                                coverArtId = artist.coverArtId,
                                artAuthority = artAuthority,
                                fallbackTitle = artist.name,
                                fallbackKind = ArtworkFallbackKind.ARTIST,
                                size = 44.dp,
                                shape = SoulbeetShapes.xs,
                            )
                            Column(
                                modifier = Modifier.weight(1f),
                                verticalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                Text(
                                    text = artist.name,
                                    style = type.body.copy(fontWeight = FontWeight.SemiBold),
                                    color = colors.textPrimary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = stringResource(
                                        R.string.android_sound_artist_plays,
                                        artist.recentPlays.toString(),
                                        artist.totalPlays.toString(),
                                    ),
                                    style = type.monoXs,
                                    color = colors.textMuted,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Surface(
                                    color = colors.leafSurface,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.35f)),
                                ) {
                                    Row(
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                                    ) {
                                        Icon(
                                            imageVector = Icons.AutoMirrored.Filled.TrendingUp,
                                            contentDescription = null,
                                            tint = colors.leafText,
                                            modifier = Modifier.size(12.dp),
                                        )
                                        Text(
                                            text = artist.badge,
                                            style = type.monoXs,
                                            color = colors.leafText,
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

    // Clickable Favorite Eras (tap to jump straight into Play a Mood filtered to that era)
    if (portrait.favoriteEras.isNotEmpty()) {
        val maxShare = portrait.favoriteEras.maxOf { it.sharePct }.coerceAtLeast(1)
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
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                FlowRow(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_sound_favorite_eras),
                        style = type.body.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                        modifier = Modifier
                            .align(Alignment.CenterVertically)
                            .padding(end = 8.dp),
                    )
                    Text(
                        text = stringResource(R.string.android_sound_tap_era_hint),
                        style = type.monoXs,
                        color = colors.leafText,
                        maxLines = 1,
                        softWrap = false,
                        modifier = Modifier.align(Alignment.CenterVertically),
                    )
                }

                portrait.favoriteEras.take(5).forEach { era ->
                    val barFraction = (era.sharePct.toFloat() / maxShare.toFloat()).coerceIn(0.08f, 1f)
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 44.dp)
                            .clip(SoulbeetShapes.xs)
                            .clickable { onJumpToEra(era) }
                            .padding(horizontal = 4.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Text(
                            text = era.label,
                            style = type.monoSm.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textPrimary,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.widthIn(min = 52.dp, max = 96.dp),
                        )
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height(10.dp)
                                .clip(SoulbeetShapes.full)
                                .background(colors.surfaceHigh),
                        ) {
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth(barFraction)
                                    .fillMaxHeight()
                                    .clip(SoulbeetShapes.full)
                                    .background(colors.leafSolid),
                            )
                        }
                        Text(
                            text = "${era.sharePct}% · ${era.trackCount}",
                            style = type.monoXs,
                            color = colors.textSecondary,
                            maxLines = 1,
                            softWrap = false,
                        )
                    }
                }
            }
        }
    }

    // Clickable Signature Sounds chips
    if (portrait.signatureSounds.isNotEmpty()) {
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
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = stringResource(R.string.android_sound_signature_sounds),
                        style = type.body.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                    )
                    Text(
                        text = stringResource(R.string.android_sound_signature_sub),
                        style = type.bodySm,
                        color = colors.textMuted,
                    )
                }

                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    portrait.signatureSounds.take(8).forEach { sound ->
                        StudioFilterChip(
                            label = sound.label,
                            countText = "${sound.sharePct}%",
                            selected = false,
                            onClick = { onJumpToStyle(sound.label) },
                        )
                    }
                }
            }
        }
    }
}
