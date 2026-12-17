package org.soulbeet.app.ui.components

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.PlaylistAdd
import androidx.compose.material.icons.automirrored.rounded.PlaylistPlay
import androidx.compose.material.icons.automirrored.rounded.QueueMusic
import androidx.compose.material.icons.rounded.QueuePlayNext
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.filled.ThumbDown
import androidx.compose.material.icons.outlined.ArrowCircleDown
import androidx.compose.material.icons.outlined.FavoriteBorder
import androidx.compose.material.icons.outlined.StarOutline
import androidx.compose.material.icons.rounded.Album
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.GraphicEq
import androidx.compose.material.icons.rounded.Person
import androidx.compose.material.icons.rounded.Radio
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.SubcomposeAsyncImage
import coil.request.ImageRequest
import kotlinx.coroutines.delay
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.R
import org.soulbeet.media.PinDownloadPhase
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.media.CoverArtContentProvider
import java.util.Locale
import kotlin.math.roundToInt

/**
 * Soulbeet's signature `seam-light` 2dp sweeping gradient (`transparent -> #FF00FF -> #00FF9D -> transparent`)
 * pinned to acquiring/importing rows and buffering mini-player edges.
 */
@Composable
fun SeamLightBar(
    active: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    if (!active) return

    val infiniteTransition = rememberInfiniteTransition(label = "seam_light")
    val phase by infiniteTransition.animateFloat(
        initialValue = -0.5f,
        targetValue = 1.5f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1400, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "seam_phase",
    )

    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(2.dp)
            .background(
                brush = Brush.linearGradient(
                    colorStops = arrayOf(
                        (phase - 0.35f).coerceIn(0f, 1f) to Color.Transparent,
                        (phase - 0.08f).coerceIn(0f, 1f) to colors.accentGlow,
                        (phase + 0.14f).coerceIn(0f, 1f) to colors.leafGlow,
                        (phase + 0.38f).coerceIn(0f, 1f) to Color.Transparent,
                    ),
                ),
            ),
    )
}

@Composable
internal fun PreparingPulseDot(
    modifier: Modifier = Modifier,
    color: Color = LocalSoulbeetColors.current.accentText,
    size: Dp = 6.dp,
    animate: Boolean = true,
) {
    val dotAlpha = if (animate) {
        val infiniteTransition = rememberInfiniteTransition(label = "preparing_pulse")
        infiniteTransition.animateFloat(
            initialValue = 0.35f,
            targetValue = 1.0f,
            animationSpec = infiniteRepeatable(
                animation = tween(durationMillis = 900, easing = FastOutSlowInEasing),
                repeatMode = RepeatMode.Reverse,
            ),
            label = "preparing_pulse_alpha",
        ).value
    } else {
        1.0f
    }
    Box(
        modifier = modifier
            .size(size)
            .clip(CircleShape)
            .background(color.copy(alpha = dotAlpha)),
    )
}

@Composable
internal fun PreparingStatusChip(
    label: String,
    modifier: Modifier = Modifier,
    isActive: Boolean = true,
    isQueued: Boolean = false,
    compact: Boolean = false,
    containerColor: Color = LocalSoulbeetColors.current.accentSurface,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val dotColor = when {
        isActive || isQueued -> colors.accentText
        else -> colors.textMuted
    }
    val borderColor = when {
        isActive -> colors.accentText.copy(alpha = 0.45f)
        isQueued -> colors.accentText.copy(alpha = 0.35f)
        else -> colors.borderDefault
    }
    Surface(
        modifier = modifier,
        color = containerColor,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, borderColor),
    ) {
        Row(
            modifier = Modifier.padding(
                horizontal = if (compact) 7.dp else 8.dp,
                vertical = if (compact) 3.dp else 4.dp,
            ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            PreparingPulseDot(
                color = dotColor,
                size = 6.dp,
                animate = isActive,
            )
            Text(
                text = label.uppercase(Locale.ROOT),
                style = if (compact) {
                    type.monoXs.copy(fontSize = 10.sp, lineHeight = 12.sp)
                } else {
                    type.monoXs
                },
                color = colors.textPrimary,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

enum class ArtworkFallbackKind {
    TRACK,
    ALBUM,
    ARTIST,
    PLAYLIST,
}

private data class FallbackGradientPalette(
    val start: Color,
    val end: Color,
    val tint: Color,
)

private val FALLBACK_STUDIO_PALETTES = listOf(
    FallbackGradientPalette(Color(0xFF281242), Color(0xFF130924), Color(0xFFD8B4FE)),
    FallbackGradientPalette(Color(0xFF12283A), Color(0xFF110A22), Color(0xFF7DD3FC)),
    FallbackGradientPalette(Color(0xFF102A26), Color(0xFF100920), Color(0xFF6EE7B7)),
    FallbackGradientPalette(Color(0xFF34142E), Color(0xFF130922), Color(0xFFF9A8D4)),
    FallbackGradientPalette(Color(0xFF2E1E16), Color(0xFF130920), Color(0xFFFCD34D)),
)

private val LEADING_BRACKET_PREFIX = Regex("^\\[[^\\]]*]\\s*")

/**
 * Extracts a clean alphanumeric monogram initial from [title], stripping leading bracketed
 * prefixes (e.g. `[T] 3+ Stars` -> `3`) and leading punctuation so fallback tiles never show `[`.
 */
internal fun extractCleanFallbackInitial(title: String): String? {
    val trimmed = title.trim()
    if (trimmed.isEmpty()) return null
    val withoutPrefix = LEADING_BRACKET_PREFIX.replace(trimmed, "").trim()
    val source = withoutPrefix.ifEmpty { trimmed }
    val firstAlnum = source.firstOrNull { it.isLetterOrDigit() } ?: return null
    return firstAlnum.uppercaseChar().toString()
}

private fun resolveSleeveSlugFromI18nKey(i18nKey: String?): String? {
    val key = i18nKey?.trim()?.lowercase(Locale.ROOT)?.takeIf { it.isNotEmpty() } ?: return null
    val mapped = when {
        key == "mix.taste_island.specialty.musical" -> "taste_island_specialty_musical"
        key == "mix.taste_island.specialty.holiday" -> "taste_island_specialty_holiday"
        key == "mix.taste_island.specialty.kids" -> "taste_island_specialty_kids"
        key.startsWith("mix.taste_island.core.") -> {
            val ordinal = key.removePrefix("mix.taste_island.core.").toIntOrNull()
            if (ordinal != null && ordinal >= 1) "taste_island_core_$ordinal" else return null
        }
        else -> normalizeMixSlug(key)
    }
    return if (mixSleeveSpecFor(mapped).motif != MixMotif.FALLBACK ||
        mapped.startsWith("taste_island_")
    ) {
        mapped
    } else {
        null
    }
}

/**
 * Resolves a playlist's [i18nKey], [slug], [name], and [kind] to a known Midnight Studio Mix Sleeve
 * slug when it matches a curated/seasonal/moment Soulbeet mix. Matches [i18nKey] and [slug] before
 * falling back to legacy English title matching so localized playlist names keep their sleeve
 * artwork. Returns `null` for regular user playlists and custom smart playlists (e.g.
 * `[T] 3+ Stars - Random`) so they display Navidrome's real 2x2 collage or the Midnight Studio
 * playlist emblem fallback.
 */
internal fun resolvePlaylistSleeveSlug(
    name: String,
    slug: String? = null,
    kind: String? = null,
    i18nKey: String? = null,
): String? {
    resolveSleeveSlugFromI18nKey(i18nKey)?.let { return it }

    val trimmedSlug = slug?.trim()?.takeIf { it.isNotEmpty() }
    if (trimmedSlug != null) {
        val normalized = normalizeMixSlug(trimmedSlug)
        if (mixSleeveSpecFor(normalized).motif != MixMotif.FALLBACK ||
            normalized.startsWith("taste_island_")
        ) {
            return normalized
        }
    }

    val lowerName = name.trim().lowercase(Locale.ROOT)
    if (lowerName.isEmpty()) return null
    val kindLower = kind?.trim()?.lowercase(Locale.ROOT)

    return when {
        lowerName == "daily mix 1" -> "taste_island_core_1"
        lowerName == "daily mix 2" -> "taste_island_core_2"
        lowerName == "daily mix 3" -> "taste_island_core_3"
        lowerName == "daily mix 4" -> "taste_island_core_4"
        lowerName == "daily mix 5" -> "taste_island_core_5"
        lowerName == "daily mix 6" -> "taste_island_core_6"
        lowerName == "musicals & showtunes" -> "taste_island_specialty_musical"
        lowerName == "holiday & christmas" -> "taste_island_specialty_holiday"
        lowerName == "kids & family" -> "taste_island_specialty_kids"
        lowerName.contains("fresh picks") || lowerName.contains("weekly radar") || lowerName == "radar" -> "weekly_radar"
        lowerName.contains("fresh arrivals") -> "fresh_arrivals"
        lowerName.contains("comfort zone") || lowerName == "comfort" -> "comfort"
        lowerName.contains("deep cuts") -> "deep_cuts"
        lowerName.contains("forgotten gems") -> "forgotten_gems"
        lowerName.contains("drive mix") -> "drive"
        lowerName.contains("evening unwind") -> "evening_unwind"
        lowerName.contains("friday night") || lowerName.contains("weekend warmup") -> "friday_night"
        lowerName.contains("sunday morning") -> "sunday_morning"
        lowerName.contains("morning boost") || lowerName == "morning" -> "morning"
        lowerName.contains("deep focus") || lowerName == "focus" -> "focus"
        lowerName.contains("dinner groove") -> "dinner_groove"
        lowerName.contains("late night") -> "late_night"
        lowerName.contains("rainy day") -> "rainy_day"
        lowerName.contains("snow day") -> "snow_day"
        lowerName.contains("storm night") -> "storm_night"
        lowerName.contains("sunny day") -> "sunny_day"
        lowerName.contains("80s") && kindLower != "user" -> "decade_80s"
        lowerName.contains("90s") && kindLower != "user" -> "decade_90s"
        (lowerName.contains("2000s") || lowerName.contains("00s")) && kindLower != "user" -> "decade_2000s"
        lowerName.contains("christmas") ||
            lowerName.contains("winter holiday") ||
            lowerName.contains("holiday mix") ||
            lowerName.contains("noël") ||
            (kindLower == "seasonal" && lowerName.contains("noel")) -> "winter_holiday"
        lowerName.contains("new year's eve") || lowerName.contains("new years eve") -> "new_years_eve"
        lowerName.contains("cozy winter") -> "cozy_winter"
        lowerName.contains("lunar new year") -> "lunar_new_year"
        lowerName.contains("valentine") -> "valentines"
        lowerName.contains("carnival") -> "carnival"
        lowerName.contains("celtic spring") -> "celtic_spring"
        lowerName.contains("summer solstice") -> "summer_solstice"
        lowerName.contains("late summer") -> "late_summer_reset"
        lowerName.contains("halloween") -> "halloween"
        kindLower == "seasonal" && lowerName.contains("spring") -> "spring"
        kindLower == "seasonal" && lowerName.contains("summer") -> "summer"
        kindLower == "seasonal" && lowerName.contains("autumn") -> "autumn"
        else -> null
    }
}

/**
 * Renders artwork for a playlist card, row, or detail header:
 * - Known Soulbeet Mixes (by [slug] or curated mix name) render their crisp [MixSleeveBackdrop].
 * - User playlists and custom smart playlists (such as `[T] 3+ Stars - Random`) load Navidrome's
 *   2x2 collage via [TrackArtwork] and fall back to a Midnight Studio playlist emblem tile.
 */
@Composable
fun PlaylistArtwork(
    name: String,
    coverArtId: String?,
    artAuthority: String,
    size: Dp,
    modifier: Modifier = Modifier,
    slug: String? = null,
    kind: String? = null,
    i18nKey: String? = null,
    shape: Shape = SoulbeetShapes.xs,
    showBorder: Boolean = true,
    isActive: Boolean = false,
) {
    val sleeveSlug = remember(name, slug, kind, i18nKey) {
        resolvePlaylistSleeveSlug(name = name, slug = slug, kind = kind, i18nKey = i18nKey)
    }
    if (sleeveSlug != null) {
        val spec = remember(sleeveSlug) { mixSleeveSpecFor(sleeveSlug) }
        val borderWidth = if (isActive) 1.5.dp else 1.dp
        val borderColor = if (isActive) spec.pillForeground.copy(alpha = 0.72f) else spec.borderColor
        Box(
            modifier = modifier
                .size(size)
                .clip(shape)
                .then(
                    if (showBorder) Modifier.border(borderWidth, borderColor, shape) else Modifier,
                ),
        ) {
            MixSleeveBackdrop(
                slug = sleeveSlug,
                layout = MixSleeveLayout.SQUARE,
                isActive = isActive,
                modifier = Modifier.matchParentSize(),
            )
        }
    } else {
        TrackArtwork(
            coverArtId = coverArtId,
            artAuthority = artAuthority,
            fallbackTitle = name,
            size = size,
            modifier = modifier,
            shape = shape,
            showBorder = showBorder,
            fallbackKind = ArtworkFallbackKind.PLAYLIST,
        )
    }
}

/**
 * Loads artwork via Coil from [CoverArtContentProvider] (`content://<authority>/art/<coverArtId>`),
 * falling back to a refined Midnight Studio emblem or clean alphanumeric monogram tile.
 */
@Composable
fun TrackArtwork(
    coverArtId: String?,
    artAuthority: String,
    fallbackTitle: String,
    size: Dp,
    modifier: Modifier = Modifier,
    shape: Shape = SoulbeetShapes.xs,
    showBorder: Boolean = true,
    fallbackKind: ArtworkFallbackKind = ArtworkFallbackKind.TRACK,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current
    val uri = remember(coverArtId, artAuthority) {
        coverArtId?.trim()?.takeIf { it.isNotEmpty() }?.let {
            CoverArtContentProvider.uriFor(artAuthority, it)
        }
    }
    val palette = remember(fallbackTitle, fallbackKind) {
        val seed = "${fallbackKind.name}:${fallbackTitle.trim().lowercase(Locale.ROOT)}"
        FALLBACK_STUDIO_PALETTES[(seed.hashCode() and 0x7FFFFFFF) % FALLBACK_STUDIO_PALETTES.size]
    }

    val placeholder: @Composable (Boolean) -> Unit = { drawBorder ->
        Box(
            modifier = Modifier
                .size(size)
                .clip(shape)
                .background(
                    Brush.linearGradient(
                        colors = if (fallbackKind == ArtworkFallbackKind.PLAYLIST) {
                            listOf(palette.start, palette.end)
                        } else {
                            listOf(colors.surfaceHigh, colors.surfaceLow)
                        },
                        start = Offset.Zero,
                        end = Offset(140f, 140f),
                    ),
                )
                .then(
                    if (drawBorder) {
                        val borderColor = if (fallbackKind == ArtworkFallbackKind.PLAYLIST) {
                            palette.tint.copy(alpha = 0.28f)
                        } else {
                            colors.borderSubtle
                        }
                        Modifier.border(1.dp, borderColor, shape)
                    } else {
                        Modifier
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (fallbackKind == ArtworkFallbackKind.PLAYLIST) {
                Icon(
                    imageVector = Icons.AutoMirrored.Rounded.QueueMusic,
                    contentDescription = null,
                    tint = palette.tint,
                    modifier = Modifier.size((size * 0.44f).coerceIn(18.dp, 44.dp)),
                )
            } else {
                val initial = remember(fallbackTitle) { extractCleanFallbackInitial(fallbackTitle) }
                if (initial != null && size >= 44.dp) {
                    Text(
                        text = initial,
                        style = if (size >= 120.dp) type.display else type.titleMd,
                        color = colors.textMuted,
                    )
                } else {
                    val fallbackIcon = when (fallbackKind) {
                        ArtworkFallbackKind.ALBUM -> Icons.Rounded.Album
                        ArtworkFallbackKind.ARTIST -> Icons.Rounded.Person
                        ArtworkFallbackKind.TRACK -> Icons.Filled.MusicNote
                        ArtworkFallbackKind.PLAYLIST -> Icons.AutoMirrored.Rounded.QueueMusic
                    }
                    Icon(
                        imageVector = fallbackIcon,
                        contentDescription = null,
                        tint = colors.textMuted,
                        modifier = Modifier.size((size * 0.45f).coerceIn(16.dp, 40.dp)),
                    )
                }
            }
        }
    }

    if (uri == null) {
        Box(modifier = modifier) { placeholder(showBorder) }
    } else {
        SubcomposeAsyncImage(
            model = ImageRequest.Builder(context)
                .data(uri)
                .crossfade(true)
                .build(),
            contentDescription = fallbackTitle,
            contentScale = ContentScale.Crop,
            loading = { placeholder(false) },
            error = { placeholder(false) },
            modifier = modifier
                .size(size)
                .clip(shape)
                .then(
                    if (showBorder) Modifier.border(1.dp, colors.borderSubtle, shape) else Modifier,
                ),
        )
    }
}

@Composable
fun OfflineDot(modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    Box(
        modifier = modifier
            .size(6.dp)
            .clip(CircleShape)
            .background(colors.leafGlow)
            .semantics { contentDescription = "Available offline" },
    )
}

/**
 * Compact gold star rating badge (e.g. `★ 4`) displayed on track rows and mini-player when rated.
 */
@Composable
fun CompactStarBadge(
    rating: Int,
    modifier: Modifier = Modifier,
) {
    if (rating <= 0) return
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        modifier = modifier
            .semantics { contentDescription = "Rated $rating out of 5 stars" },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Icon(
            imageVector = Icons.Filled.Star,
            contentDescription = null,
            tint = colors.gold,
            modifier = Modifier.size(12.dp),
        )
        Text(
            text = "$rating",
            style = type.monoXs,
            color = colors.gold,
            maxLines = 1,
            softWrap = false,
        )
    }
}

/**
 * Canonical centered track-number gutter cell for numbered track lists on Android.
 *
 * Uses a centered fixed-width (`24.dp`) tabular-mono slot instead of `TextAlign.End` so single-,
 * double-, and triple-digit numbers sit optically centered when paired with matching row start
 * padding and gap (e.g. `8.dp` start padding + `8.dp` spacer).
 */
@Composable
fun TrackIndexCell(
    number: Int,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Text(
        text = "$number",
        style = type.monoSm,
        color = colors.textMuted,
        textAlign = TextAlign.Center,
        maxLines = 1,
        softWrap = false,
        modifier = modifier.widthIn(min = 24.dp),
    )
}

/**
 * Unified track list row supporting Owned Library, Pending Discovery (with inline Keep/Drop and
 * horizontal swipe triage), and Unowned Catalog (`0.78` opacity + `Acquire & Play` + `seam-light`).
 */
@Composable
fun TrackRow(
    title: String,
    artist: String,
    durationSecs: Long?,
    coverArtId: String?,
    artAuthority: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    isPlaying: Boolean = false,
    isOfflineCached: Boolean = false,
    isUnavailableOffline: Boolean = false,
    isPendingDiscovery: Boolean = false,
    discoveryExpiryLabel: String? = null,
    isStarred: Boolean = false,
    userRating: Int = 0,
    isUnownedCatalog: Boolean = false,
    isAcquiring: Boolean = false,
    acquiringLabel: String? = null,
    onStarClick: (() -> Unit)? = null,
    onKeepClick: (() -> Unit)? = null,
    onDropClick: (() -> Unit)? = null,
    onRemoveClick: (() -> Unit)? = null,
    removeLabel: String = "Remove from library",
    removeIcon: ImageVector = Icons.Rounded.DeleteOutline,
    onAddToPlaylistClick: (() -> Unit)? = null,
    onShareClick: (() -> Unit)? = null,
    onPlayNextClick: (() -> Unit)? = null,
    onAddToQueueClick: (() -> Unit)? = null,
    onStartRadioClick: (() -> Unit)? = null,
    onSoundProfileClick: (() -> Unit)? = null,
    onGoToAlbumClick: (() -> Unit)? = null,
    onGoToArtistClick: (() -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val haptics = LocalHapticFeedback.current
    var dragOffsetX by remember(title, artist) { mutableFloatStateOf(0f) }
    val currentKeepClick by rememberUpdatedState(onKeepClick)
    val currentDropClick by rememberUpdatedState(onDropClick)

    val swipeModifier = if (isPendingDiscovery && (onKeepClick != null || onDropClick != null)) {
        Modifier.pointerInput(title, artist, isPendingDiscovery) {
            detectHorizontalDragGestures(
                onDragEnd = {
                    when {
                        dragOffsetX > 140f -> {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            currentKeepClick?.invoke()
                        }
                        dragOffsetX < -140f -> {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            currentDropClick?.invoke()
                        }
                    }
                    dragOffsetX = 0f
                },
                onDragCancel = { dragOffsetX = 0f },
                onHorizontalDrag = { _, dragAmount ->
                    dragOffsetX = (dragOffsetX + dragAmount).coerceIn(-220f, 220f)
                },
            )
        }
    } else {
        Modifier
    }

    val rowAlpha = when {
        isUnavailableOffline -> 0.42f
        isUnownedCatalog && !isAcquiring -> 0.78f
        else -> 1f
    }

    Column(modifier = modifier.fillMaxWidth()) {
        Box(modifier = Modifier.fillMaxWidth()) {
            // Subtle swipe background hint for Discovery rows
            if (isPendingDiscovery && dragOffsetX != 0f) {
                val isKeepHint = dragOffsetX > 0f
                Row(
                    modifier = Modifier
                        .matchParentSize()
                        .clip(SoulbeetShapes.sm)
                        .background(if (isKeepHint) colors.leafSurface else colors.crimsonSurface)
                        .padding(horizontal = 16.dp),
                    horizontalArrangement = if (isKeepHint) Arrangement.Start else Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = if (isKeepHint) "KEEP" else "DROP",
                        style = type.monoXs,
                        color = if (isKeepHint) colors.leafText else colors.crimsonText,
                    )
                }
            }

            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .offset { IntOffset(dragOffsetX.roundToInt(), 0) }
                    .then(swipeModifier)
                    .heightIn(min = 60.dp)
                    .clip(SoulbeetShapes.sm)
                    .background(if (isPlaying) colors.surfaceLow else Color.Transparent)
                    .clickable(enabled = !isUnavailableOffline && !isAcquiring, onClick = onClick)
                    .alpha(rowAlpha)
                    .padding(horizontal = 12.dp, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TrackArtwork(
                    coverArtId = coverArtId,
                    artAuthority = artAuthority,
                    fallbackTitle = title,
                    size = 44.dp,
                    shape = SoulbeetShapes.xs,
                )

                Spacer(modifier = Modifier.width(12.dp))

                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            text = title,
                            style = type.body,
                            color = if (isPlaying) colors.leafText else colors.textPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (isOfflineCached) {
                            OfflineDot()
                        }
                    }

                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            text = if (isUnavailableOffline) "$artist · Not cached" else artist,
                            style = type.bodySm,
                            color = colors.textSecondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (userRating > 0) {
                            CompactStarBadge(rating = userRating)
                        }
                        if (isPendingDiscovery && !discoveryExpiryLabel.isNullOrBlank()) {
                            Surface(
                                color = colors.goldSurface,
                                shape = SoulbeetShapes.full,
                            ) {
                                Text(
                                    text = discoveryExpiryLabel,
                                    style = type.monoXs,
                                    color = colors.gold,
                                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                                )
                            }
                        }
                    }
                }

                Spacer(modifier = Modifier.width(8.dp))

                when {
                    isUnownedCatalog -> {
                        Surface(
                            modifier = Modifier.height(32.dp),
                            color = if (isAcquiring) colors.accentSurface else colors.surfaceHigh,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(
                                1.dp,
                                if (isAcquiring) colors.accentText.copy(alpha = 0.45f) else colors.borderDefault,
                            ),
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(5.dp),
                            ) {
                                Icon(
                                    imageVector = Icons.Filled.CloudDownload,
                                    contentDescription = null,
                                    tint = if (isAcquiring) colors.accentText else colors.leafText,
                                    modifier = Modifier.size(14.dp),
                                )
                                Text(
                                    text = if (isAcquiring) (acquiringLabel ?: "ACQUIRING…") else "ACQUIRE",
                                    style = type.monoXs,
                                    color = if (isAcquiring) colors.accentText else colors.textPrimary,
                                    maxLines = 1,
                                    softWrap = false,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.widthIn(max = 112.dp),
                                )
                            }
                        }
                    }

                    isPendingDiscovery && onKeepClick != null && onDropClick != null -> {
                        IconButton(
                            onClick = {
                                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                onDropClick()
                            },
                            modifier = Modifier.size(48.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.ThumbDown,
                                contentDescription = "Drop Discovery track",
                                tint = colors.crimsonText,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                        Spacer(modifier = Modifier.width(12.dp))
                        IconButton(
                            onClick = {
                                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                onKeepClick()
                            },
                            modifier = Modifier.size(48.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Check,
                                contentDescription = "Keep Discovery track",
                                tint = colors.leafText,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }

                    else -> {
                        if (durationSecs != null && durationSecs > 0L) {
                            Text(
                                text = FormattingUtils.formatDurationSecs(durationSecs),
                                style = type.monoSm,
                                color = colors.textMuted,
                            )
                        }
                        if (onStarClick != null) {
                            IconButton(
                                onClick = {
                                    haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    onStarClick()
                                },
                                modifier = Modifier.size(48.dp),
                            ) {
                                Icon(
                                    imageVector = if (isStarred) Icons.Filled.Favorite else Icons.Outlined.FavoriteBorder,
                                    contentDescription = if (isStarred) "Remove from favorites" else "Favorite track",
                                    tint = if (isStarred) colors.accentText else colors.textMuted,
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                        val canShare = onShareClick != null && !isPendingDiscovery && !isUnownedCatalog
                        val hasPrimaryMenuItems = onPlayNextClick != null ||
                            onAddToQueueClick != null ||
                            onStartRadioClick != null ||
                            onSoundProfileClick != null ||
                            onAddToPlaylistClick != null ||
                            onGoToAlbumClick != null ||
                            onGoToArtistClick != null ||
                            canShare
                        val hasOverflowMenu = hasPrimaryMenuItems || onRemoveClick != null
                        if (hasOverflowMenu) {
                            var menuExpanded by remember { mutableStateOf(false) }
                            Box {
                                IconButton(
                                    onClick = { menuExpanded = true },
                                    modifier = Modifier.size(48.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Filled.MoreVert,
                                        contentDescription = "Track options",
                                        tint = colors.textMuted,
                                        modifier = Modifier.size(20.dp),
                                    )
                                }
                                DropdownMenu(
                                    expanded = menuExpanded,
                                    onDismissRequest = { menuExpanded = false },
                                    containerColor = colors.surfaceHigh,
                                ) {
                                    if (onPlayNextClick != null) {
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = "Play Next",
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.Rounded.QueuePlayNext,
                                                    contentDescription = null,
                                                    tint = colors.leafText,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onPlayNextClick()
                                            },
                                        )
                                    }
                                    if (onAddToQueueClick != null) {
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = "Add to Queue",
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.AutoMirrored.Rounded.PlaylistPlay,
                                                    contentDescription = null,
                                                    tint = colors.leafText,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onAddToQueueClick()
                                            },
                                        )
                                    }
                                    if (onStartRadioClick != null) {
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = "Start Radio",
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.Rounded.Radio,
                                                    contentDescription = null,
                                                    tint = colors.accentText,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onStartRadioClick()
                                            },
                                        )
                                    }
                                    if (onSoundProfileClick != null) {
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = "Sound Profile & Similar",
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.Rounded.GraphicEq,
                                                    contentDescription = null,
                                                    tint = colors.leafText,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onSoundProfileClick()
                                            },
                                        )
                                    }
                                    if (onAddToPlaylistClick != null) {
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = "Add to Playlist",
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.AutoMirrored.Rounded.PlaylistAdd,
                                                    contentDescription = null,
                                                    tint = colors.leafText,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onAddToPlaylistClick()
                                            },
                                        )
                                    }
                                    if (onGoToAlbumClick != null) {
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = "Go to Album",
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.Rounded.Album,
                                                    contentDescription = null,
                                                    tint = colors.textSecondary,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onGoToAlbumClick()
                                            },
                                        )
                                    }
                                    if (onGoToArtistClick != null) {
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = "Go to Artist",
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.Rounded.Person,
                                                    contentDescription = null,
                                                    tint = colors.textSecondary,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onGoToArtistClick()
                                            },
                                        )
                                    }
                                    if (canShare) {
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = "Share with Household",
                                                    style = type.bodySm,
                                                    color = colors.textPrimary,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = Icons.Rounded.Share,
                                                    contentDescription = null,
                                                    tint = colors.leafText,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onShareClick?.invoke()
                                            },
                                        )
                                    }
                                    if (onRemoveClick != null) {
                                        if (hasPrimaryMenuItems) {
                                            HorizontalDivider(color = colors.borderSubtle)
                                        }
                                        DropdownMenuItem(
                                            text = {
                                                Text(
                                                    text = removeLabel,
                                                    style = type.bodySm,
                                                    color = colors.crimsonText,
                                                )
                                            },
                                            leadingIcon = {
                                                Icon(
                                                    imageVector = removeIcon,
                                                    contentDescription = null,
                                                    tint = colors.crimsonText,
                                                )
                                            },
                                            onClick = {
                                                menuExpanded = false
                                                onRemoveClick()
                                            },
                                        )
                                    }
                                }
                            }
                        } else if (onRemoveClick != null) {
                            IconButton(
                                onClick = onRemoveClick,
                                modifier = Modifier.size(48.dp),
                            ) {
                                Icon(
                                    imageVector = removeIcon,
                                    contentDescription = removeLabel,
                                    tint = colors.textMuted,
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
        if (isAcquiring) {
            SeamLightBar(active = true)
        }
    }
}

/**
 * Symmetric Discovery curation row: equal-weight Drop and Keep pills flanking a
 * mathematically centered 48dp Like/Favorite circle.
 */
@Composable
fun DiscoveryCurationRow(
    onDrop: () -> Unit,
    onStarAndKeep: () -> Unit,
    onKeep: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    isStarred: Boolean = false,
    starContentDescription: String? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val haptics = LocalHapticFeedback.current
    val disabledAlpha = if (enabled) 1f else 0.5f
    val resolvedStarCd = starContentDescription ?: stringResource(
        if (isStarred) R.string.android_player_unstar_cd else R.string.android_player_star_and_keep_cd,
    )

    Row(
        modifier = modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Surface(
            onClick = {
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                onDrop()
            },
            enabled = enabled,
            color = colors.crimsonSurface,
            border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
            shape = SoulbeetShapes.full,
            modifier = Modifier
                .weight(1f)
                .heightIn(min = 48.dp)
                .alpha(disabledAlpha),
        ) {
            Row(
                modifier = Modifier.padding(horizontal = 8.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Icons.Filled.ThumbDown,
                    contentDescription = null,
                    tint = colors.crimsonText,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(modifier = Modifier.width(5.dp))
                Text(
                    text = stringResource(R.string.android_curation_drop),
                    style = type.body.copy(fontSize = 13.sp, lineHeight = 17.sp),
                    color = colors.crimsonText,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        Surface(
            onClick = {
                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onStarAndKeep()
            },
            enabled = enabled,
            color = colors.accentSurface,
            border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
            shape = CircleShape,
            modifier = Modifier
                .size(48.dp)
                .alpha(disabledAlpha),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    imageVector = if (isStarred) Icons.Filled.Favorite else Icons.Outlined.FavoriteBorder,
                    contentDescription = resolvedStarCd,
                    tint = colors.accentText,
                    modifier = Modifier.size(22.dp),
                )
            }
        }

        Button(
            onClick = {
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                onKeep()
            },
            enabled = enabled,
            contentPadding = PaddingValues(horizontal = 8.dp, vertical = 12.dp),
            colors = ButtonDefaults.buttonColors(
                containerColor = colors.leafSolid,
                contentColor = colors.leafInk,
                disabledContainerColor = colors.leafSolid.copy(alpha = 0.5f),
                disabledContentColor = colors.leafInk.copy(alpha = 0.5f),
            ),
            shape = SoulbeetShapes.full,
            modifier = Modifier
                .weight(1f)
                .heightIn(min = 48.dp),
        ) {
            Icon(
                imageVector = Icons.Filled.Check,
                contentDescription = null,
                modifier = Modifier.size(16.dp),
            )
            Spacer(modifier = Modifier.width(5.dp))
            Text(
                text = stringResource(R.string.android_curation_keep),
                style = type.body.copy(fontSize = 13.sp, lineHeight = 17.sp),
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/**
 * Interactive 1-5 star gold rating strip with configurable button size (default 48dp touch targets).
 */
@Composable
fun StarStrip(
    rating: Int,
    onRate: (Int) -> Unit,
    modifier: Modifier = Modifier,
    buttonSize: Dp = 48.dp,
) {
    val colors = LocalSoulbeetColors.current
    Row(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        for (star in 1..5) {
            val filled = star <= rating
            IconButton(
                onClick = { onRate(if (star == rating) 0 else star) },
                modifier = Modifier.size(buttonSize),
            ) {
                Icon(
                    imageVector = if (filled) Icons.Filled.Star else Icons.Outlined.StarOutline,
                    contentDescription = "Rate $star stars",
                    tint = if (filled) colors.gold else colors.textMuted,
                    modifier = Modifier.size(22.dp),
                )
            }
        }
    }
}

/**
 * 5-second non-blocking Undo snackbar with live linear shrinking countdown rail along bottom edge.
 */
@Composable
fun UndoDropSnackbar(
    pending: PendingDropAction,
    onUndo: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    var remainingFraction by remember(pending.trackId, pending.createdAtMs) {
        mutableFloatStateOf(1f)
    }

    LaunchedEffect(pending.trackId, pending.createdAtMs) {
        val total = pending.durationMs.coerceAtLeast(100L).toFloat()
        while (true) {
            val elapsed = (System.currentTimeMillis() - pending.createdAtMs).coerceAtLeast(0L)
            remainingFraction = (1f - (elapsed / total)).coerceIn(0f, 1f)
            if (remainingFraction <= 0f) break
            delay(50L)
        }
    }

    Surface(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp),
        color = colors.surfaceHigh,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderDefault),
    ) {
        Column {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    val headline = when (pending.mode) {
                        PendingDropMode.DropDiscovery -> {
                            val origin = pending.sourceLabel?.let { " from $it" }.orEmpty()
                            "Dropped \"${pending.title}\"$origin"
                        }
                        PendingDropMode.DeleteFromLibrary -> "Deleting \"${pending.title}\" from Library"
                        PendingDropMode.UnstarAndHide -> "Hiding \"${pending.title}\" from your mixes"
                    }
                    Text(
                        text = headline,
                        style = type.body,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = pending.artist,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                TextButton(
                    onClick = onUndo,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text(
                        text = "UNDO",
                        style = type.monoSm,
                        color = colors.leafText,
                    )
                }
            }

            // Live shrinking countdown rail
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(3.dp)
                    .background(colors.surfaceLow),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(remainingFraction)
                        .height(3.dp)
                        .background(colors.crimsonText),
                )
            }
        }
    }
}

internal data class HeroScrimSpec(
    val horizontalStops: List<Pair<Float, Float>>,
    val verticalStops: List<Pair<Float, Float>>?,
)

internal fun seasonalHeroScrimSpec(hasPhotoArt: Boolean, isOled: Boolean): HeroScrimSpec =
    if (hasPhotoArt) {
        HeroScrimSpec(
            horizontalStops = listOf(
                0.0f to 0.94f,
                0.56f to 0.80f,
                1.0f to 0.48f,
            ),
            verticalStops = listOf(
                0.0f to 0.0f,
                0.45f to 0.0f,
                1.0f to 0.92f,
            ),
        )
    } else {
        HeroScrimSpec(
            horizontalStops = listOf(
                0.0f to if (isOled) 0.84f else 0.80f,
                0.54f to if (isOled) 0.50f else 0.46f,
                1.0f to 0.06f,
            ),
            verticalStops = null,
        )
    }

/**
 * Reusable offline download icon button for playlist, mix, artist, and album rows:
 * - Downloading: determinate (or indeterminate while resolving) circular progress ring.
 * - Downloaded/Pinned: filled green check circle.
 * - Idle: outlined download circle.
 */
@Composable
fun OfflineDownloadIconButton(
    isPinned: Boolean,
    downloadProgress: PinDownloadProgress?,
    onClick: () -> Unit,
    contentDescriptionTarget: String,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    IconButton(
        onClick = onClick,
        modifier = modifier.size(48.dp),
    ) {
        when {
            downloadProgress != null && downloadProgress.phase != PinDownloadPhase.DOWNLOADING -> {
                val queued = downloadProgress.phase == PinDownloadPhase.QUEUED
                Icon(
                    imageVector = if (queued) Icons.Rounded.Schedule else Icons.Filled.ErrorOutline,
                    contentDescription = if (queued) "Cancel queued download for $contentDescriptionTarget"
                    else "Remove incomplete download for $contentDescriptionTarget",
                    tint = if (queued) colors.leafText else colors.crimsonText,
                    modifier = Modifier.size(22.dp),
                )
            }

            downloadProgress != null -> {
                val cd = "Cancel offline download for $contentDescriptionTarget"
                val progressFraction = downloadProgress.fraction
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.semantics { contentDescription = cd },
                ) {
                    if (progressFraction != null) {
                        CircularProgressIndicator(
                            progress = { progressFraction },
                            modifier = Modifier.size(22.dp),
                            strokeWidth = 2.5.dp,
                            color = colors.leafText,
                            trackColor = colors.surfaceHighest,
                        )
                    } else {
                        CircularProgressIndicator(
                            modifier = Modifier.size(22.dp),
                            strokeWidth = 2.5.dp,
                            color = colors.leafText,
                            trackColor = colors.surfaceHighest,
                        )
                    }
                }
            }

            isPinned -> {
                Icon(
                    imageVector = Icons.Rounded.CheckCircle,
                    contentDescription = "Remove offline download for $contentDescriptionTarget",
                    tint = colors.leafText,
                    modifier = Modifier.size(22.dp),
                )
            }

            else -> {
                Icon(
                    imageVector = Icons.Outlined.ArrowCircleDown,
                    contentDescription = "Download $contentDescriptionTarget for offline",
                    tint = colors.textMuted,
                    modifier = Modifier.size(22.dp),
                )
            }
        }
    }
}

/**
 * Pill-shaped offline download action button used in hero cards and detail sheets.
 */
@Composable
fun OfflineDownloadActionButton(
    isPinned: Boolean,
    downloadProgress: PinDownloadProgress?,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    downloadedLabel: String = "Downloaded",
    idleLabel: String = "Download",
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isIncomplete = downloadProgress?.phase == PinDownloadPhase.INCOMPLETE
    val isActive = downloadProgress != null || isPinned
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        shape = SoulbeetShapes.full,
        border = BorderStroke(
            1.dp,
            when {
                !enabled -> colors.borderSubtle
                isIncomplete -> colors.crimsonText.copy(alpha = 0.5f)
                isActive -> colors.leafText.copy(alpha = 0.5f)
                else -> colors.borderDefault
            },
        ),
        colors = ButtonDefaults.outlinedButtonColors(
            containerColor = when {
                !enabled -> Color.Transparent
                isIncomplete -> colors.crimsonSurface
                isActive -> colors.leafSurface
                else -> Color.Transparent
            },
            contentColor = when {
                isIncomplete -> colors.crimsonText
                isActive -> colors.leafText
                else -> colors.textPrimary
            },
            disabledContainerColor = Color.Transparent,
            disabledContentColor = colors.textDisabled,
        ),
        modifier = modifier.heightIn(min = 48.dp),
    ) {
        when {
            downloadProgress != null && downloadProgress.phase != PinDownloadPhase.DOWNLOADING -> {
                val queued = downloadProgress.phase == PinDownloadPhase.QUEUED
                val tint = when {
                    !enabled -> colors.textDisabled
                    queued -> colors.leafText
                    else -> colors.crimsonText
                }
                Icon(
                    imageVector = if (queued) Icons.Rounded.Schedule else Icons.Filled.ErrorOutline,
                    contentDescription = if (queued) "Cancel download" else "Remove download",
                    tint = tint,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = if (queued) "Queued" else "Incomplete",
                    style = type.bodySm,
                    color = tint,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            downloadProgress != null -> {
                val progressTint = if (enabled) colors.leafText else colors.textDisabled
                val fraction = downloadProgress.fraction
                if (fraction != null) {
                    CircularProgressIndicator(
                        progress = { fraction },
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = progressTint,
                        trackColor = colors.surfaceHighest,
                    )
                } else {
                    CircularProgressIndicator(
                        modifier = Modifier.size(16.dp),
                        strokeWidth = 2.dp,
                        color = progressTint,
                        trackColor = colors.surfaceHighest,
                    )
                }
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = if (downloadProgress.total > 0) {
                        "Downloading ${downloadProgress.completed}/${downloadProgress.total}"
                    } else {
                        "Downloading..."
                    },
                    style = type.bodySm,
                    color = progressTint,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            isPinned -> {
                Icon(
                    imageVector = Icons.Rounded.CheckCircle,
                    contentDescription = null,
                    tint = if (enabled) colors.leafText else colors.textDisabled,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = downloadedLabel,
                    style = type.bodySm,
                    color = if (enabled) colors.leafText else colors.textDisabled,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            else -> {
                val idleTint = if (enabled) colors.textPrimary else colors.textDisabled
                Icon(
                    imageVector = Icons.Outlined.ArrowCircleDown,
                    contentDescription = null,
                    tint = idleTint,
                    modifier = Modifier.size(18.dp),
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(
                    text = idleLabel,
                    style = type.bodySm,
                    color = idleTint,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/**
 * In-sheet floating notice/error banner for ModalBottomSheet overlays, since ModalBottomSheet
 * renders in a separate Dialog window above Scaffold's snackbar host. Tapping the banner
 * dismisses it immediately.
 */
@Composable
fun SheetNoticeBanner(
    notice: UiNotice?,
    onDismiss: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    if (notice == null || notice.message.isBlank()) return
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val isError = notice.isError
    Surface(
        onClick = onDismiss,
        color = if (isError) colors.crimsonSurface else colors.surfaceHigh,
        shape = SoulbeetShapes.md,
        border = BorderStroke(
            1.dp,
            if (isError) colors.crimsonText.copy(alpha = 0.5f) else colors.borderDefault,
        ),
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 12.dp),
    ) {
        Text(
            text = notice.message,
            style = type.bodySm,
            color = if (isError) colors.crimsonText else colors.textPrimary,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
        )
    }
}

/**
 * Compact Seasonal Spotlight hero strip. Culture Steering and Offline Download live inside
 * Mix Detail so the main feed remains uncluttered.
 */
@Composable
fun SlimSeasonalHeroStrip(
    mix: ContextualMixUi,
    onPlay: () -> Unit,
    onOpenDetail: () -> Unit,
    modifier: Modifier = Modifier,
    isActive: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sleeveSpec = remember(mix.slug) { mixSleeveSpecFor(mix.slug) }
    val scrimSpec = remember(colors.isOled) {
        seasonalHeroScrimSpec(hasPhotoArt = false, isOled = colors.isOled)
    }
    val horizontalScrim = remember(scrimSpec, colors.canvas) {
        Brush.horizontalGradient(
            colorStops = scrimSpec.horizontalStops.map { (pos, alpha) ->
                pos to colors.canvas.copy(alpha = alpha)
            }.toTypedArray(),
        )
    }
    val canPlayHero = !(mix.isPreparing && mix.trackCount == 0)
    val trackWord = if (mix.trackCount == 1) "track" else "tracks"
    val compactSub = if (!canPlayHero) {
        mix.preparationStatusLabel() ?: "Preparing seasonal spotlight"
    } else {
        "${mix.trackCount} $trackWord · ${mix.steering.shortLabel} blend · Tap to steer"
    }

    val heroBorder = if (isActive) {
        BorderStroke(1.5.dp, sleeveSpec.pillForeground.copy(alpha = 0.78f))
    } else {
        BorderStroke(1.dp, sleeveSpec.borderColor)
    }

    Surface(
        onClick = onOpenDetail,
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 92.dp),
        color = colors.surface,
        shape = SoulbeetShapes.lg,
        border = heroBorder,
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            MixSleeveBackdrop(
                slug = mix.slug,
                layout = MixSleeveLayout.WIDE,
                isActive = isActive,
                modifier = Modifier.matchParentSize(),
            )
            Box(
                modifier = Modifier
                    .matchParentSize()
                    .background(horizontalScrim),
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 14.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Surface(
                            color = colors.goldSurface,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.gold.copy(alpha = 0.35f)),
                        ) {
                            Text(
                                text = "SEASONAL SPOTLIGHT",
                                style = type.monoXs.copy(fontSize = 10.sp, lineHeight = 12.sp),
                                color = colors.gold,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                            )
                        }
                        if (mix.isPreparing) {
                            PreparingStatusChip(
                                label = mix.compactPreparationPillLabel() ?: "Preparing",
                                isActive = mix.isActivelyPreparing,
                                isQueued = mix.isQueued,
                                compact = true,
                                containerColor = Color(0xCC1E0A33),
                                modifier = Modifier.weight(1f, fill = false),
                            )
                        }
                    }

                    Text(
                        text = mix.title,
                        style = type.titleMd,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = compactSub,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }

                if (canPlayHero) {
                    Surface(
                        onClick = onPlay,
                        shape = CircleShape,
                        color = colors.leafSolid,
                        modifier = Modifier.size(48.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.Filled.PlayArrow,
                                contentDescription = "Play ${mix.title}",
                                tint = colors.leafInk,
                                modifier = Modifier.size(24.dp),
                            )
                        }
                    }
                } else {
                    Surface(
                        onClick = onOpenDetail,
                        shape = CircleShape,
                        color = Color(0xCC1E0A33),
                        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.45f)),
                        modifier = Modifier.size(48.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            if (mix.isActivelyPreparing) {
                                CircularProgressIndicator(
                                    color = colors.accentText,
                                    trackColor = colors.surfaceHighest,
                                    strokeWidth = 2.dp,
                                    modifier = Modifier.size(18.dp),
                                )
                            } else {
                                Icon(
                                    imageVector = Icons.Rounded.Schedule,
                                    contentDescription = compactSub,
                                    tint = if (mix.isQueued) colors.accentText else colors.textMuted,
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

/**
 * Multi-Listener Delete Guard bottom sheet shown before removing any permanent library track.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MultiListenerGuardSheet(
    preview: DeleteGuardPreviewUi,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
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
                .padding(horizontal = 24.dp)
                .padding(bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            val dropMode = preview.toPendingDropMode()
            val isHardDelete = dropMode == PendingDropMode.DeleteFromLibrary
            val isDiscoveryDrop = dropMode == PendingDropMode.DropDiscovery
            val householdListeners = preview.otherListeners.filter { it.isHouseholdListenerProtection }
            val otherBlocks = preview.otherListeners.filterNot { it.isHouseholdListenerProtection }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(44.dp)
                        .clip(CircleShape)
                        .background(
                            if (isHardDelete || isDiscoveryDrop) {
                                colors.crimsonSurface
                            } else {
                                colors.leafSurface
                            },
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = Icons.Filled.Shield,
                        contentDescription = null,
                        tint = if (isHardDelete || isDiscoveryDrop) colors.crimsonText else colors.leafText,
                    )
                }
                Column(modifier = Modifier.weight(1f)) {
                    val sheetTitle = when {
                        isDiscoveryDrop -> "Drop Discovery Track?"
                        isHardDelete -> "Remove from Library?"
                        householdListeners.isNotEmpty() -> "Shared Household Track"
                        else -> "Protected Library Track"
                    }
                    Text(
                        text = sheetTitle,
                        style = type.titleMd,
                        color = colors.textPrimary,
                    )
                    Text(
                        text = "${preview.trackTitle} · ${preview.trackArtist}",
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            when {
                isDiscoveryDrop -> {
                    Text(
                        text = "This track is still staged in Discovery. Dropping removes it from your triage queue after a 5-second Undo window.",
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }

                isHardDelete -> {
                    Text(
                        text = "Confirming will permanently delete this track from disk and your Beets library after a 5-second Undo window.",
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                    if (preview.ownPlaylists.isNotEmpty()) {
                        Text(
                            text = "Also in your playlists: ${preview.ownPlaylists.joinToString(", ")}",
                            style = type.monoSm,
                            color = colors.textMuted,
                        )
                    }
                }

                householdListeners.isNotEmpty() -> {
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(14.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Text(
                                text = "PROTECTED BY OTHER LISTENERS",
                                style = type.monoXs,
                                color = colors.leafText,
                            )
                            householdListeners.forEach { protection ->
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                ) {
                                    Box(
                                        modifier = Modifier
                                            .size(32.dp)
                                            .clip(CircleShape)
                                            .background(colors.accentSurface),
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        Text(
                                            text = protection.summary.trim().firstOrNull()?.uppercase() ?: "?",
                                            style = type.monoSm,
                                            color = colors.accentText,
                                        )
                                    }
                                    Text(
                                        text = protection.summary,
                                        style = type.bodySm,
                                        color = colors.textPrimary,
                                    )
                                }
                            }
                        }
                    }
                    Text(
                        text = "File kept on disk for other household listeners: confirming will unstar and rate 1★ to hide it from your mixes.",
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }

                else -> {
                    if (otherBlocks.isNotEmpty()) {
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
                                Text(
                                    text = "DELETION GUARD ACTIVE",
                                    style = type.monoXs,
                                    color = colors.leafText,
                                )
                                otherBlocks.forEach { protection ->
                                    Text(
                                        text = protection.summary,
                                        style = type.bodySm,
                                        color = colors.textPrimary,
                                    )
                                }
                            }
                        }
                    }
                    Text(
                        text = preview.blockReason
                            ?: "File is kept safe on disk: confirming will unstar and rate 1★ to hide it from your mixes.",
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                OutlinedButton(
                    onClick = onDismiss,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 48.dp),
                ) {
                    Text(text = "Cancel", style = type.body, color = colors.textPrimary)
                }

                val confirmLabel = when (dropMode) {
                    PendingDropMode.DropDiscovery -> "Drop Track"
                    PendingDropMode.DeleteFromLibrary -> "Delete Track"
                    PendingDropMode.UnstarAndHide -> "Hide from My Mixes"
                }
                Button(
                    onClick = onConfirm,
                    shape = SoulbeetShapes.full,
                    colors = ButtonDefaults.buttonColors(
                        containerColor = if (isHardDelete || isDiscoveryDrop) {
                            colors.crimsonSolid
                        } else {
                            colors.accentSolid
                        },
                        contentColor = colors.textPrimary,
                    ),
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 48.dp),
                ) {
                    Text(
                        text = confirmLabel,
                        style = type.body,
                    )
                }
            }
        }
    }
}

private fun formatAlbumBytes(bytes: Long): String {
    val kb = 1024.0
    val mb = kb * 1024.0
    val gb = mb * 1024.0
    val b = bytes.toDouble()
    return when {
        b >= gb -> String.format(Locale.US, "%.2f GB", b / gb)
        b >= mb -> String.format(Locale.US, "%.1f MB", b / mb)
        b >= kb -> String.format(Locale.US, "%.0f KB", b / kb)
        else -> "$bytes B"
    }
}

/**
 * Confirmation bottom sheet shown before deleting an album from disk and Beets.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AlbumDeleteGuardSheet(
    preview: AlbumDeleteGuardPreviewUi,
    busy: Boolean,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = { if (!busy) onDismiss() },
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
                .padding(horizontal = 24.dp)
                .padding(bottom = 32.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            val isDestructive = preview.isDeleteAll || preview.isPartialDelete
            val sizeSuffix = if (preview.deletableBytes > 0L) {
                " (${formatAlbumBytes(preview.deletableBytes)})"
            } else {
                ""
            }

            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Box(
                    modifier = Modifier
                        .size(44.dp)
                        .clip(CircleShape)
                        .background(
                            if (isDestructive) colors.crimsonSurface else colors.leafSurface,
                        ),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        imageVector = if (isDestructive) Icons.Filled.DeleteOutline else Icons.Filled.Shield,
                        contentDescription = null,
                        tint = if (isDestructive) colors.crimsonText else colors.leafText,
                    )
                }
                Column(modifier = Modifier.weight(1f)) {
                    val sheetTitle = when {
                        preview.isDeleteAll -> "Delete album permanently?"
                        preview.isPartialDelete -> "Delete album tracks?"
                        preview.isProtectAll -> "Shared Library Album"
                        else -> "Deletion Unavailable"
                    }
                    Text(
                        text = sheetTitle,
                        style = type.titleMd,
                        color = colors.textPrimary,
                    )
                    val subtitle = if (preview.artist.isNotBlank()) {
                        "${preview.albumName} · ${preview.artist}"
                    } else {
                        preview.albumName
                    }
                    Text(
                        text = subtitle,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            val bodyCopy = when {
                preview.isDeleteAll ->
                    "Confirming will permanently delete ${preview.removableTracks} of ${preview.totalTracks} track(s)$sizeSuffix from disk and your Beets library. This cannot be undone."
                preview.isPartialDelete ->
                    "Confirming will permanently delete ${preview.removableTracks} of ${preview.totalTracks} track(s)$sizeSuffix from disk and Beets. Shared or unavailable tracks will remain untouched on disk."
                preview.isProtectAll ->
                    "Every track on this album is used by other listeners and will remain on disk. Confirming will unstar and hide all ${preview.protectedTracks} track(s) from your mixes."
                else ->
                    "This album cannot be deleted right now. All files remain untouched on disk."
            }
            Text(
                text = bodyCopy,
                style = type.bodySm,
                color = colors.textSecondary,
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
                    if (preview.deletableTracks > 0) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("Permanent delete from disk & Beets", style = type.bodySm, color = colors.crimsonText)
                            Text("${preview.deletableTracks}$sizeSuffix", style = type.monoSm, color = colors.crimsonText)
                        }
                    }
                    if (preview.pendingDiscoveryTracks > 0) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("Drop from Discovery staging", style = type.bodySm, color = colors.textPrimary)
                            Text("${preview.pendingDiscoveryTracks}", style = type.monoSm, color = colors.textPrimary)
                        }
                    }
                    if (preview.protectedTracks > 0) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("Kept on disk · unstar & hide", style = type.bodySm, color = colors.leafText)
                            Text("${preview.protectedTracks}", style = type.monoSm, color = colors.leafText)
                        }
                    }
                    if (preview.hardBlockedTracks > 0) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Text("Unavailable (skipped)", style = type.bodySm, color = colors.textMuted)
                            Text("${preview.hardBlockedTracks}", style = type.monoSm, color = colors.textMuted)
                        }
                    }
                }
            }

            if (preview.ownPlaylists.isNotEmpty()) {
                Text(
                    text = "Also in your playlists: ${preview.ownPlaylists.joinToString(", ")}",
                    style = type.monoSm,
                    color = colors.textMuted,
                )
            }

            if (preview.otherListeners.isNotEmpty()) {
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
                        Text(
                            text = "PROTECTED BY OTHER LISTENERS",
                            style = type.monoXs,
                            color = colors.leafText,
                        )
                        preview.otherListeners.forEach { protection ->
                            Text(
                                text = protection.summary,
                                style = type.bodySm,
                                color = colors.textPrimary,
                            )
                        }
                    }
                }
            }

            if (preview.blockReasons.isNotEmpty()) {
                Surface(
                    color = colors.surface,
                    shape = SoulbeetShapes.md,
                    border = BorderStroke(1.dp, colors.borderSubtle),
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        preview.blockReasons.forEach { reason ->
                            Text(
                                text = reason,
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                }
            }

            HorizontalDivider(color = colors.borderSubtle)

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                if (preview.isHardBlocked) {
                    OutlinedButton(
                        onClick = onDismiss,
                        enabled = !busy,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 48.dp),
                    ) {
                        Text(text = "Close", style = type.body, color = colors.textPrimary)
                    }
                } else {
                    OutlinedButton(
                        onClick = onDismiss,
                        enabled = !busy,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = 48.dp),
                    ) {
                        Text(text = "Cancel", style = type.body, color = colors.textPrimary)
                    }

                    val confirmLabel = when {
                        busy -> "Deleting…"
                        preview.isDeleteAll -> "Delete Album"
                        preview.isPartialDelete -> {
                            val noun = if (preview.removableTracks == 1) "Track" else "Tracks"
                            "Delete ${preview.removableTracks} $noun"
                        }
                        else -> "Hide from My Mixes"
                    }
                    Button(
                        onClick = onConfirm,
                        enabled = !busy,
                        shape = SoulbeetShapes.full,
                        colors = ButtonDefaults.buttonColors(
                            containerColor = if (isDestructive) colors.crimsonSolid else colors.accentSolid,
                            contentColor = colors.textPrimary,
                        ),
                        modifier = Modifier
                            .weight(1f)
                            .heightIn(min = 48.dp),
                    ) {
                        Text(text = confirmLabel, style = type.body)
                    }
                }
            }
        }
    }
}
