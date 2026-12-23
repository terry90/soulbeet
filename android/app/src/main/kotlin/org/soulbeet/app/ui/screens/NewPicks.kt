package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.Instant
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.R
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.rollingMixFor
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.DecisionIcons
import org.soulbeet.app.ui.components.DecisionSize
import org.soulbeet.app.ui.components.DiscoveryCurationRow
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.keptFree
import org.soulbeet.app.ui.localizedDiscoveryProfileLabel
import org.soulbeet.app.ui.localizedMixTitle

private val CardShape = RoundedCornerShape(14.dp)

/** Which pick stands on the card. It stays on its song when picks before it come or go. */
internal data class ShownPick(
    val at: Int = 0,
    val id: String? = null,
    /** The one that left the card. It comes back to the card after Undo or a refusal. */
    val left: String? = null,
) {
    fun follow(picks: List<String>): ShownPick {
        val back = picks.indexOf(left)
        val still = picks.indexOf(id)
        val at = when {
            back >= 0 -> back
            still >= 0 -> still
            at < picks.size -> at
            else -> 0
        }
        val gone = when {
            back >= 0 -> null
            still < 0 -> id ?: left
            else -> left
        }
        return ShownPick(at, picks.getOrNull(at), gone)
    }

    fun next(picks: List<String>): ShownPick {
        val at = (at + 1) % picks.size.coerceAtLeast(1)
        return ShownPick(at, picks.getOrNull(at))
    }
}

/** The new songs from Discovery, one at a time. */
@Composable
internal fun NewPicks(
    state: AppUiState,
    mixes: List<ContextualMixUi>,
    artAuthority: String,
    onPreview: (TriageCardItem) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val haptics = LocalHapticFeedback.current
    val picks = state.triageDeck
    val ids = picks.map { it.discovery.id }
    val playing = state.effectivePlayback.currentTrackId.takeIf { state.effectivePlayback.isPlaying }

    var savedAt by rememberSaveable { mutableStateOf(0) }
    var savedId by rememberSaveable {
        mutableStateOf(picks.firstOrNull { it.discovery.songId == playing && playing != null }?.discovery?.id)
    }
    var left by rememberSaveable { mutableStateOf<String?>(null) }
    val shown = ShownPick(savedAt, savedId, left).follow(ids)
    fun show(pick: ShownPick) {
        savedAt = pick.at
        savedId = pick.id
        left = pick.left
    }
    SideEffect { show(shown) }
    val card = picks.getOrNull(shown.at)
    // Room for a reason stands in every card or in none, so that the buttons stay where they are.
    var reasons by rememberSaveable { mutableStateOf(false) }
    if (!reasons && remember(picks) { picks.any { it.reason() != null } }) reasons = true

    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.discover_new_picks_heading),
                style = type.titleMd,
                color = colors.textPrimary,
                modifier = Modifier.weight(1f).semantics { heading() },
            )
            if (card != null) {
                val small = type.bodySm.copy(fontWeight = FontWeight.Medium)
                Text(
                    text = stringResource(R.string.discover_pick_of, shown.at + 1, picks.size),
                    style = small,
                    color = colors.textSecondary,
                )
                val canSkip = picks.size > 1
                Row(
                    modifier = Modifier
                        .clip(SoulbeetShapes.xs)
                        .clickable(enabled = canSkip, role = Role.Button) {
                            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            val next = shown.next(ids)
                            show(next)
                            if (playing != null && playing == card.discovery.songId) onPreview(picks[next.at])
                        }
                        .alpha(if (canSkip) 1f else 0.42f)
                        .heightIn(min = 48.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Icon(DecisionIcons.Skip, null, tint = colors.textSecondary, modifier = Modifier.size(16.dp))
                    Text(
                        text = stringResource(R.string.discover_triage_skip),
                        style = small.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textSecondary,
                    )
                }
            }
        }
        when {
            card != null -> PickCard(
                pick = card,
                mix = mixes.rollingMixFor(card.discovery.profileSlug, card.discovery.mixSlug),
                artAuthority = artAuthority,
                isPlaying = playing != null && playing == card.discovery.songId,
                pressEndsPreview = state.effectivePlayback.pressEndsPreview,
                keepsReason = reasons,
                onPreview = { onPreview(card) },
            )
            !state.hasLoadedLibrarySnapshot || state.isCompletingInitialSync -> NoPick(
                title = stringResource(
                    if (state.isCompletingInitialSync) {
                        R.string.android_discover_syncing_tracks
                    } else {
                        R.string.android_discover_loading_tracks
                    },
                ),
                working = true,
            )
            else -> {
                val waiting = !state.config.offlineOnly && !state.isRefreshingDiscovery && mixes.isNotEmpty() &&
                    mixes.all { it.trackCount == 0 && it.preparationState == "pending" && it.preparationPhase == null }
                NoPick(
                    title = stringResource(
                        if (waiting) R.string.android_mix_awaiting_title else R.string.android_common_all_caught_up,
                    ),
                    line = stringResource(
                        if (waiting) R.string.android_mix_awaiting_body else R.string.android_discover_all_reviewed,
                    ),
                )
            }
        }
    }
}

private fun TriageCardItem.reason(): String? = FormattingUtils.parseDiscoveryReason(discovery.reasonJson)

@Composable
private fun PickCard(
    pick: TriageCardItem,
    mix: ContextualMixUi?,
    artAuthority: String,
    isPlaying: Boolean,
    pressEndsPreview: Boolean,
    keepsReason: Boolean,
    onPreview: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val discovery = pick.discovery
    val expiresSoon = remember(discovery.expiresAt) {
        runCatching { Instant.parse(discovery.expiresAt.orEmpty().trim()) }.getOrNull()
            ?.let { it.toEpochMilli() - System.currentTimeMillis() <= 24L * 60L * 60L * 1_000L } ?: false
    }
    val reason = remember(discovery.reasonJson) { pick.reason() }
    val album = discovery.album?.trim()
        ?.takeIf { it.isNotEmpty() && !it.equals(discovery.title.trim(), ignoreCase = true) }

    Surface(
        color = colors.surface,
        shape = CardShape,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(15.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                PickCover(pick, artAuthority, isPlaying, pressEndsPreview, onPreview)
                Column(modifier = Modifier.weight(1f)) {
                    Row(
                        modifier = Modifier.heightIn(min = 20.dp),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (expiresSoon) {
                            Tag(
                                stringResource(R.string.android_discover_expiring_24h),
                                colors.crimsonSurface,
                                colors.crimsonText,
                            )
                        } else if (reason == null) {
                            Tag(
                                stringResource(R.string.android_discover_picked_for_you),
                                colors.leafSurface,
                                colors.leafText,
                            )
                        }
                        Tag(
                            text = (
                                mix?.localizedMixTitle()
                                    ?: localizedDiscoveryProfileLabel(discovery.profileSlug, discovery.mixSlug)
                                ).uppercase(),
                            fill = colors.surfaceHigh,
                            ink = colors.textSecondary,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                    }
                    Text(
                        text = discovery.title,
                        style = type.body.copy(fontSize = 16.sp, fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(top = 6.dp),
                    )
                    Text(
                        text = listOfNotNull(discovery.artist, album).joinToString(" · "),
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (keepsReason) Row(
                        modifier = Modifier.padding(top = 4.dp),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        if (reason != null) {
                            Icon(
                                imageVector = DecisionIcons.Sparkles,
                                contentDescription = null,
                                tint = colors.accentText,
                                modifier = Modifier.padding(top = 2.dp).size(14.dp),
                            )
                        }
                        Text(
                            text = reason.orEmpty(),
                            style = type.bodySm,
                            color = colors.textSecondary,
                            minLines = 2,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            DiscoveryCurationRow(
                song = DecisionSong.of(discovery),
                size = DecisionSize.WORDS,
                modifier = Modifier.keptFree().widthIn(max = 420.dp),
            )
        }
    }
}

@Composable
private fun PickCover(
    pick: TriageCardItem,
    artAuthority: String,
    isPlaying: Boolean,
    pressEndsPreview: Boolean,
    onPreview: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val haptics = LocalHapticFeedback.current
    val name = stringResource(
        when {
            isPlaying && pressEndsPreview -> R.string.discover_preview_stop
            isPlaying -> R.string.android_discover_pause_preview_cd
            else -> R.string.android_discover_play_preview_cd
        },
    )
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .size(64.dp)
            .clip(RoundedCornerShape(10.dp))
            .clickable(role = Role.Button) {
                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onPreview()
            }
            .semantics { contentDescription = name },
    ) {
        TrackArtwork(
            coverArtId = pick.track?.coverArtId,
            artAuthority = artAuthority,
            fallbackTitle = pick.discovery.title,
            size = 64.dp,
            shape = RoundedCornerShape(10.dp),
        )
        Surface(
            color = if (isPlaying) colors.leafSolid else Color.Black.copy(alpha = 0.65f),
            shape = CircleShape,
            modifier = Modifier.size(30.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = if (isPlaying) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                    contentDescription = null,
                    tint = if (isPlaying) colors.leafInk else Color.White,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

@Composable
private fun Tag(text: String, fill: Color, ink: Color, modifier: Modifier = Modifier) {
    Surface(color = fill, shape = SoulbeetShapes.full, modifier = modifier) {
        Text(
            text = text,
            style = LocalSoulbeetTypography.current.monoXs.copy(fontSize = 9.5.sp, lineHeight = 12.sp),
            color = ink,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
        )
    }
}

/** Says why there is no pick. Stands in the place of the card. */
@Composable
private fun NoPick(title: String, line: String? = null, working: Boolean = false) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.surface,
        shape = CardShape,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(
            modifier = Modifier.padding(16.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (working) {
                CircularProgressIndicator(color = colors.accentText, strokeWidth = 2.dp, modifier = Modifier.size(20.dp))
            }
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(title, style = type.body.copy(fontWeight = FontWeight.SemiBold), color = colors.textPrimary)
                line?.let { Text(it, style = type.bodySm, color = colors.textSecondary) }
            }
        }
    }
}
