package org.soulbeet.app.ui.components

import androidx.compose.ui.platform.LocalConfiguration
import android.graphics.drawable.BitmapDrawable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.windowInsetsPadding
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
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.Hyphens
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.PlaylistAdd
import androidx.compose.material.icons.automirrored.rounded.PlaylistPlay
import androidx.compose.material.icons.automirrored.rounded.QueueMusic
import androidx.compose.material.icons.rounded.QueuePlayNext
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.DeleteOutline
import androidx.compose.material.icons.filled.MusicNote
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.Star
import androidx.compose.material.icons.outlined.ArrowCircleDown
import androidx.compose.material.icons.outlined.StarOutline
import androidx.compose.material.icons.outlined.WarningAmber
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
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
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
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.SubcomposeAsyncImage
import coil.compose.SubcomposeAsyncImageContent
import coil.request.ImageRequest
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.soulbeet.app.AlbumDeletionUi
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.DecisionOff
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecision
import org.soulbeet.app.SongRemovalUi
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.media.PinDownloadPhase
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.localizedCompactPreparationPillLabel
import org.soulbeet.app.ui.localizedPreparationStatusLabel
import org.soulbeet.app.ui.localizedShortLabel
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

private val MIX_KINDS = setOf("discovery", "rolling", "seasonal", "moment")

/**
 * The sleeve of a playlist that client-core took for a mix, or `null`: every other playlist shows
 * its own cover, also one with the name of a mix.
 */
internal fun resolvePlaylistSleeveSlug(slug: String?, kind: String?): String? {
    if (kind?.trim()?.lowercase(Locale.ROOT) !in MIX_KINDS) return null
    val normalized = normalizeMixSlug(slug?.trim().orEmpty())
    val known = mixSleeveSpecFor(normalized).motif != MixMotif.FALLBACK || normalized.startsWith("taste_island_")
    return normalized.takeIf { known }
}

/**
 * Renders artwork for a playlist card, row, or detail header:
 * - Known Soulbeet Mixes (by [slug] and [kind]) render their crisp [MixSleeveBackdrop].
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
    shape: Shape = SoulbeetShapes.xs,
    showBorder: Boolean = true,
    isActive: Boolean = false,
) {
    val sleeveSlug = remember(slug, kind) { resolvePlaylistSleeveSlug(slug = slug, kind = kind) }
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
    onArtworkTint: ((Color) -> Unit)? = null,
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
            model = remember(context, uri) {
                ImageRequest.Builder(context).data(uri).crossfade(true).build()
            },
            contentDescription = fallbackTitle,
            contentScale = ContentScale.Crop,
            loading = { placeholder(false) },
            success = { state ->
                SubcomposeAsyncImageContent()
                if (onArtworkTint != null && state.result.request.data == uri) {
                    val bitmap = (state.result.drawable as? BitmapDrawable)?.bitmap
                    val publish by rememberUpdatedState(onArtworkTint)
                    LaunchedEffect(uri, bitmap) {
                        if (bitmap != null) {
                            withContext(Dispatchers.Default) { bitmap.artworkTint() }?.let(publish)
                        }
                    }
                }
            },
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
    val availableOfflineCd = stringResource(R.string.android_comp_available_offline_cd)
    Box(
        modifier = modifier
            .size(6.dp)
            .clip(CircleShape)
            .background(colors.leafGlow)
            .semantics { contentDescription = availableOfflineCd },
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
    val ratedStarsCd = stringResource(R.string.android_comp_rated_stars_cd, rating.toString())
    Row(
        modifier = modifier
            .semantics { contentDescription = ratedStarsCd },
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
 * padding and gap (e.g. `8.dp` start padding + `8.dp` spacer). With `TextAlign.Start` they begin on
 * the line of the cover and the headings above them.
 */
@Composable
fun TrackIndexCell(
    number: Int,
    modifier: Modifier = Modifier,
    textAlign: TextAlign = TextAlign.Center,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Text(
        text = "$number",
        style = type.monoSm,
        color = colors.textMuted,
        textAlign = textAlign,
        maxLines = 1,
        softWrap = false,
        modifier = modifier.widthIn(min = 24.dp),
    )
}

/** Screen width in dp for each step of text size below which a song row is tight. */
private const val TightRowWidth = 260f

/**
 * Unified track list row supporting Owned Library, Pending Discovery (Drop and Keep, and where a list
 * wants it a swipe), and Unowned Catalog (`0.78` opacity + `Acquire & Play` + `seam-light`).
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
    /** Left from an earlier question: dimmed, and it plays nothing. Its other buttons still work. */
    isHeld: Boolean = false,
    /** Gives the row its buttons: Drop and Keep, or the heart. */
    song: DecisionSong? = null,
    /** The heart in a list that the song can leave with it. */
    onHeart: (() -> Unit)? = null,
    /** A Discovery song can be swiped to Keep or Drop. */
    swipes: Boolean = false,
    discoveryExpiryLabel: String? = null,
    userRating: Int = 0,
    isUnownedCatalog: Boolean = false,
    isAcquiring: Boolean = false,
    acquiringLabel: String? = null,
    onRemoveClick: (() -> Unit)? = null,
    removeLabel: String? = null,
    removeIcon: ImageVector = Icons.Rounded.DeleteOutline,
    onAddToPlaylistClick: (() -> Unit)? = null,
    onShareClick: (() -> Unit)? = null,
    onPlayNextClick: (() -> Unit)? = null,
    onAddToQueueClick: (() -> Unit)? = null,
    onStartRadioClick: (() -> Unit)? = null,
    onSoundProfileClick: (() -> Unit)? = null,
    onGoToAlbumClick: (() -> Unit)? = null,
    onGoToArtistClick: (() -> Unit)? = null,
    /** On the page of its album: a number instead of the cover, and only what the album does not say. */
    inAlbum: AlbumSong? = null,
    /** For Search: a play button where the catalog has its download, the heart in the menu, and a long title whole. */
    playSlot: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val haptics = LocalHapticFeedback.current
    val resolvedRemoveLabel = removeLabel ?: stringResource(R.string.android_player_remove_library_cd)
    var dragOffsetX by remember(title, artist) { mutableFloatStateOf(0f) }
    val decisions = LocalSongDecisions.current
    val albumTakesPress = rememberTakesPress()
    val takesPress = { inAlbum == null || albumTakesPress() }
    val isPendingDiscovery = song?.isDiscovery == true
    // A song kept here keeps its buttons as long as the row shows it.
    val waitedHere = remember(song?.trackId) { arrayOf(false) }
    if (isPendingDiscovery) waitedHere[0] = true
    val hasPlaySlot = playSlot && !waitedHere[0]
    val swiped by rememberUpdatedState(song)

    val swipeModifier = if (isPendingDiscovery && swipes) {
        Modifier.pointerInput(song?.trackId, decisions) {
            detectHorizontalDragGestures(
                onDragEnd = {
                    when {
                        dragOffsetX > 140f -> {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            swiped?.let { decisions.decide(it, SongDecision.KEEP) }
                        }
                        dragOffsetX < -140f -> {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            swiped?.let { decisions.decide(it, SongDecision.DROP) }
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
        isUnavailableOffline -> if (inAlbum != null) 0.5f else 0.42f
        isUnownedCatalog && !isAcquiring -> 0.78f
        else -> 1f
    }
    val heldAlpha = if (isHeld) 0.7f else 1f

    // Large text on a narrow phone: cover and time give their room to the words.
    val isTight = inAlbum == null &&
        LocalConfiguration.current.screenWidthDp / LocalDensity.current.fontScale < TightRowWidth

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
                    Icon(
                        imageVector = if (isKeepHint) DecisionIcons.Keep else DecisionIcons.Drop,
                        contentDescription = null,
                        tint = if (isKeepHint) colors.leafText else colors.crimsonText,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }

            // The surface is a layer of its own, so it does not cut off the dots that reach past it.
            val touches = remember { MutableInteractionSource() }
            val label = inAlbum?.let { albumSongLabel(it, isCurrent = isPlaying, isUnavailable = isUnavailableOffline) }
            Box(
                Modifier
                    .matchParentSize()
                    .offset { IntOffset(dragOffsetX.roundToInt(), 0) }
                    .clip(SoulbeetShapes.sm)
                    .background(
                        when {
                            !isPlaying -> Color.Transparent
                            // The page of an album is a sheet, which has the low surface itself.
                            inAlbum != null -> colors.surface
                            else -> colors.surfaceLow
                        },
                    )
                    .indication(touches, LocalIndication.current),
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .offset { IntOffset(dragOffsetX.roundToInt(), 0) }
                    .then(swipeModifier)
                    .heightIn(min = SongHeight)
                    .clickable(
                        interactionSource = touches,
                        indication = null,
                        enabled = !isUnavailableOffline && !isAcquiring && !isHeld,
                        onClick = { if (takesPress()) onClick() },
                    )
                    .then(if (label != null) Modifier.semantics { contentDescription = label } else Modifier)
                    .graphicsLayer { alpha = rowAlpha }
                    .padding(horizontal = SongReach, vertical = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (inAlbum != null) {
                    AlbumSongMark(inAlbum, isCurrent = isPlaying)
                } else if (!isTight) {
                    TrackArtwork(
                        coverArtId = coverArtId,
                        artAuthority = artAuthority,
                        fallbackTitle = title,
                        size = 44.dp,
                        shape = SoulbeetShapes.xs,
                        modifier = Modifier.alpha(heldAlpha),
                    )
                }

                if (!isTight) Spacer(modifier = Modifier.width(12.dp))

                Column(
                    modifier = Modifier
                        .weight(1f)
                        .alpha(heldAlpha),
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
                            maxLines = when {
                                inAlbum != null -> 2
                                playSlot -> 3
                                isTight -> 2
                                else -> 1
                            },
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (isOfflineCached) {
                            OfflineDot()
                        }
                    }

                    if (inAlbum != null) AlbumSongFacts(inAlbum, isUnavailableOffline) else Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            text = if (isUnavailableOffline) {
                                stringResource(R.string.android_comp_not_cached, artist)
                            } else {
                                artist
                            },
                            style = type.bodySm,
                            color = colors.textSecondary,
                            maxLines = if (isTight) 2 else 1,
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
                                    text = if (isAcquiring) {
                                        acquiringLabel ?: stringResource(R.string.android_comp_acquiring_upper)
                                    } else {
                                        stringResource(R.string.android_comp_acquire_upper)
                                    },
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

                    else -> {
                        if (inAlbum == null && !isTight && durationSecs != null && durationSecs > 0L && !isPendingDiscovery) {
                            Text(
                                text = FormattingUtils.formatDurationSecs(durationSecs),
                                style = type.monoSm,
                                color = colors.textMuted,
                            )
                        }
                        val canShare = onShareClick != null && !isPendingDiscovery && !isUnownedCatalog
                        val onAddToPlaylist = onAddToPlaylistClick?.takeIf { song?.isInLibrary != false }
                        val hasPrimaryMenuItems = onPlayNextClick != null ||
                            onAddToQueueClick != null ||
                            onStartRadioClick != null ||
                            onSoundProfileClick != null ||
                            onAddToPlaylist != null ||
                            onGoToAlbumClick != null ||
                            onGoToArtistClick != null ||
                            canShare
                        val seasonal = song?.takeIf { it.isSeasonal }
                        val hasMenu = hasPrimaryMenuItems || onRemoveClick != null || seasonal != null
                        // The dots end on the page margin, their button at the edge of the page. So does a circle.
                        Row(
                            Modifier.reachesOver(
                                end = if (hasMenu) 16.dp else if (hasPlaySlot) 8.dp else 4.dp,
                                vertical = 2.dp,
                            ),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (hasPlaySlot) {
                                IconButton(
                                    onClick = onClick,
                                    enabled = !isUnavailableOffline && !isHeld,
                                    modifier = Modifier.size(48.dp),
                                ) {
                                    Icon(
                                        imageVector = Icons.Filled.PlayArrow,
                                        contentDescription = stringResource(R.string.player_play_track_aria, title),
                                        tint = colors.textSecondary,
                                        modifier = Modifier.size(24.dp),
                                    )
                                }
                            } else {
                                song?.let {
                                    DiscoveryCurationRow(
                                        song = it,
                                        size = DecisionSize.CIRCLES,
                                        keepsRoom = inAlbum?.hadChoices == true,
                                        onHeart = onHeart,
                                    )
                                }
                            }
                            if (hasMenu) {
                                DotsMenu(
                                    label = stringResource(R.string.android_comp_track_options_cd),
                                    title = title,
                                    subtitle = artist,
                                    tint = colors.textMuted,
                                    dotsToEnd = 16.dp,
                                    takesPress = takesPress,
                                ) {
                                    song?.takeIf { hasPlaySlot }?.let {
                                        MenuEntry(
                                            if (it.isStarred) DecisionIcons.HeartFilled else DecisionIcons.Heart,
                                            stringResource(
                                                if (it.isStarred) R.string.player_unfavorite_track else R.string.player_favorite_track,
                                            ),
                                            { decisions.decide(it, SongDecision.FAVORITE) },
                                        )
                                    }
                                    onPlayNextClick?.let {
                                        MenuEntry(Icons.Rounded.QueuePlayNext, stringResource(R.string.android_common_play_next), it)
                                    }
                                    onAddToQueueClick?.let {
                                        MenuEntry(Icons.AutoMirrored.Rounded.PlaylistPlay, stringResource(R.string.android_common_add_to_queue), it)
                                    }
                                    onStartRadioClick?.let {
                                        MenuEntry(Icons.Rounded.Radio, stringResource(R.string.android_comp_start_radio), it)
                                    }
                                    onSoundProfileClick?.let {
                                        MenuEntry(Icons.Rounded.GraphicEq, stringResource(R.string.android_track_sound_title), it)
                                    }
                                    onAddToPlaylist?.let {
                                        MenuEntry(Icons.AutoMirrored.Rounded.PlaylistAdd, stringResource(R.string.android_common_add_to_playlist), it)
                                    }
                                    seasonal?.let {
                                        MenuEntry(
                                            DecisionIcons.AddToLibrary,
                                            stringResource(R.string.player_add_to_library),
                                            { decisions.decide(it, SongDecision.ADD_TO_LIBRARY) },
                                        )
                                    }
                                    onGoToAlbumClick?.let {
                                        MenuEntry(Icons.Rounded.Album, stringResource(R.string.android_comp_go_to_album), it)
                                    }
                                    onGoToArtistClick?.let {
                                        MenuEntry(Icons.Rounded.Person, stringResource(R.string.android_comp_go_to_artist), it)
                                    }
                                    onShareClick?.takeIf { canShare }?.let {
                                        MenuEntry(Icons.Rounded.Share, stringResource(R.string.android_comp_share_household), it)
                                    }
                                    if (hasPrimaryMenuItems && (onRemoveClick != null || seasonal != null)) MenuDivider()
                                    onRemoveClick?.let {
                                        MenuEntry(removeIcon, resolvedRemoveLabel, it, tone = MenuTone.DANGER)
                                    }
                                    seasonal?.let {
                                        MenuEntry(
                                            Icons.Rounded.DeleteOutline,
                                            stringResource(R.string.player_remove_from_mix),
                                            { decisions.decide(it, SongDecision.REMOVE) },
                                            tone = MenuTone.DANGER,
                                        )
                                    }
                                }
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
 * Interactive 1-5 star gold rating strip with configurable button size (default 48dp touch targets).
 */
@Composable
fun StarStrip(
    rating: Int,
    onRate: (Int) -> Unit,
    modifier: Modifier = Modifier,
    buttonSize: Dp = 48.dp,
    off: DecisionOff? = null,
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
                enabled = off != DecisionOff.LEAVING,
                modifier = Modifier.size(buttonSize).switchedOff(off != null),
            ) {
                Icon(
                    imageVector = if (filled) Icons.Filled.Star else Icons.Outlined.StarOutline,
                    contentDescription = stringResource(R.string.android_comp_rate_stars_cd, star.toString()),
                    tint = if (filled) colors.gold else colors.textMuted,
                    modifier = Modifier.size(22.dp),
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
 * - Incomplete: a warning sign, a press goes on with the songs that are missing.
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
                    imageVector = if (queued) Icons.Rounded.Schedule else Icons.Outlined.WarningAmber,
                    contentDescription = stringResource(
                        if (queued) {
                            R.string.android_comp_cancel_queued_dl_cd
                        } else {
                            R.string.android_comp_rest_dl_cd
                        },
                        contentDescriptionTarget,
                    ),
                    tint = if (queued) colors.leafText else colors.gold,
                    modifier = Modifier.size(22.dp),
                )
            }

            downloadProgress != null -> {
                val cd = stringResource(R.string.android_comp_cancel_dl_target_cd, contentDescriptionTarget)
                val progressFraction = downloadProgress.fraction
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.semantics { contentDescription = cd },
                ) {
                    if (progressFraction != null) {
                        CircularProgressIndicator(
                            progress = { progressFraction },
                            modifier = Modifier.size(18.dp),
                            strokeWidth = 2.5.dp,
                            color = colors.leafText,
                            trackColor = colors.surfaceHighest,
                        )
                    } else {
                        CircularProgressIndicator(
                            modifier = Modifier.size(18.dp),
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
                    contentDescription = stringResource(R.string.android_comp_remove_dl_target_cd, contentDescriptionTarget),
                    tint = colors.leafText,
                    modifier = Modifier.size(22.dp),
                )
            }

            else -> {
                Icon(
                    imageVector = Icons.Outlined.ArrowCircleDown,
                    contentDescription = stringResource(R.string.android_comp_download_target_cd, contentDescriptionTarget),
                    tint = colors.textMuted,
                    modifier = Modifier.size(22.dp),
                )
            }
        }
    }
}

@Composable
internal fun EqualWidthActions(
    fillWidth: Boolean = false,
    reverseWhenStacked: Boolean = false,
    content: @Composable () -> Unit,
) {
    Layout(content = content) { buttons, constraints ->
        val gap = 8.dp.roundToPx()
        val widest = buttons.maxOf { it.maxIntrinsicWidth(Constraints.Infinity) }
        val rowWidth = widest * buttons.size + gap * (buttons.size - 1)
        val stacked = rowWidth > constraints.maxWidth
        val width = when {
            stacked -> constraints.maxWidth
            fillWidth -> (constraints.maxWidth - gap * (buttons.size - 1)) / buttons.size
            else -> widest
        }
        // A label that wraps even at full width sets the height of both buttons.
        val wraps = widest > width
        val minHeight = if (wraps) buttons.maxOf { it.maxIntrinsicHeight(width) } else 0
        val cell = Constraints(minWidth = width, maxWidth = width, minHeight = minHeight)
        val items = buttons.map { it.measure(cell) }
        val height = items.maxOf { it.height }
        val step = if (wraps || fillWidth) height + gap else height
        val totalHeight = if (stacked) step * (items.size - 1) + height else height
        layout(if (stacked || fillWidth) constraints.maxWidth else rowWidth, totalHeight) {
            items.forEachIndexed { index, item ->
                if (stacked) {
                    val row = if (reverseWhenStacked) items.lastIndex - index else index
                    item.placeRelative(0, row * step)
                } else {
                    item.placeRelative(index * (width + gap), 0)
                }
            }
        }
    }
}

@Composable
internal fun SheetContent(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .windowInsetsPadding(WindowInsets.displayCutout.only(WindowInsetsSides.Horizontal))
            .imePadding(),
        content = content,
    )
}

/** Keep the heading, status, rows and trailing actions in a single scroll range. */
@Composable
internal fun SheetList(
    rowSpacing: Dp = 8.dp,
    contentKey: Any? = Unit,
    undoNotice: UndoNotice? = null,
    onUndo: ((key: String) -> Unit)? = null,
    /** Kept by whoever shows the sheet again where it was. */
    place: LazyListState? = null,
    content: LazyListScope.() -> Unit,
) {
    SheetContent {
        // Keep the position across refreshes, but start a different album or playlist at its heading.
        val listState = place ?: key(contentKey) { rememberLazyListState() }
        val undoRoom = rememberUndoRoom(least = 88.dp)
        LazyColumn(
            state = listState,
            modifier = Modifier.fillMaxWidth(),
            contentPadding = PaddingValues(
                start = 16.dp, end = 16.dp, bottom = if (onUndo == null) 24.dp else undoRoom.height,
            ),
            verticalArrangement = Arrangement.spacedBy(rowSpacing),
            content = content,
        )
        if (onUndo != null) {
            UndoNoticeBar(undoNotice, onUndo, Modifier.overEnd().fitsInto(undoRoom).padding(16.dp))
        }
    }
}

internal fun LazyListScope.sheetSection(
    spacing: Dp = 12.dp,
    content: @Composable ColumnScope.() -> Unit,
) {
    item {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(spacing), content = content)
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
    val compactSub = if (!canPlayHero) {
        mix.localizedPreparationStatusLabel() ?: stringResource(R.string.android_comp_seasonal_preparing)
    } else {
        val tracksPart = pluralStringResource(R.plurals.android_plural_tracks, mix.trackCount, mix.trackCount)
        val blendPart = mix.steering.localizedShortLabel(mix.countryCode)
        stringResource(R.string.android_comp_seasonal_blend_sub, tracksPart, blendPart)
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
                                text = stringResource(R.string.android_comp_seasonal_spotlight),
                                style = type.monoXs.copy(fontSize = 10.sp, lineHeight = 12.sp),
                                color = colors.gold,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                            )
                        }
                        if (mix.isPreparing) {
                            PreparingStatusChip(
                                label = mix.localizedCompactPreparationPillLabel()
                                    ?: stringResource(R.string.android_mix_prep_preparing),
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
                                contentDescription = stringResource(R.string.android_common_play_item_cd, mix.title),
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
 * Multi-Listener Delete Guard bottom sheet shown before removing any permanent library track,
 * from the check of the song to its answer.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MultiListenerGuardSheet(
    removal: SongRemovalUi,
    /** Whether the one star that hiding gives can delete the song later. True while not known. */
    oneStarMayDelete: Boolean,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val preview = removal.preview
    val dropMode = preview?.toPendingDropMode()
    val isHardDelete = dropMode == PendingDropMode.DeleteFromLibrary
    val isDiscoveryDrop = dropMode == PendingDropMode.DropDiscovery
    val leavesMix = preview?.isSeasonal == true
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        RemovalContent(
            actions = {
                val offers = mapOf(
                    PendingDropMode.DropDiscovery to stringResource(
                        if (leavesMix) R.string.player_remove_from_mix else R.string.android_guard_drop_track_btn,
                    ),
                    PendingDropMode.DeleteFromLibrary to stringResource(R.string.android_guard_delete_track_btn),
                    PendingDropMode.UnstarAndHide to stringResource(R.string.guard_hide_from_mixes),
                )
                RemovalActions(
                    offers = offers.values.toList(),
                    label = offers[dropMode],
                    checking = preview == null,
                    destructive = isHardDelete || isDiscoveryDrop,
                    onDismiss = onDismiss,
                    onConfirm = onConfirm,
                )
            },
        ) {
            val (householdListeners, otherBlocks) =
                preview?.otherListeners.orEmpty().partition { it.isHouseholdListenerProtection }

            RemovalHeading(
                headings = if (leavesMix) {
                    listOf(R.string.player_remove_from_mix_title)
                } else {
                    listOf(
                        R.string.guard_checking_file,
                        R.string.android_guard_drop_title,
                        R.string.android_guard_remove_title,
                        R.string.android_guard_shared_title,
                        R.string.android_guard_protected_title,
                    )
                },
                heading = when {
                    preview == null -> R.string.guard_checking_file
                    leavesMix -> R.string.player_remove_from_mix_title
                    isDiscoveryDrop -> R.string.android_guard_drop_title
                    isHardDelete -> R.string.android_guard_remove_title
                    householdListeners.isNotEmpty() -> R.string.android_guard_shared_title
                    else -> R.string.android_guard_protected_title
                },
                subject = "${removal.title} · ${removal.artist}",
                mark = Icons.Filled.Shield.takeIf { preview != null },
                destructive = isHardDelete || isDiscoveryDrop,
            )

            when {
                // With the room of what a song of one listener gets, so that the heading stays.
                preview == null -> ChangingWords(
                    words = listOf(stringResource(R.string.android_guard_hard_delete_body)),
                    showing = stringResource(R.string.guard_checking_file_body),
                    style = type.bodySm.copy(color = colors.textSecondary),
                    contentAlignment = Alignment.TopStart,
                )

                isDiscoveryDrop -> {
                    Text(
                        text = stringResource(
                            if (leavesMix) R.string.player_remove_from_mix_body else R.string.android_guard_drop_body,
                        ),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }

                isHardDelete -> {
                    Text(
                        text = stringResource(R.string.android_guard_hard_delete_body),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                    if (preview.ownPlaylists.isNotEmpty()) {
                        Text(
                            text = stringResource(
                                R.string.android_guard_in_playlists,
                                preview.ownPlaylists.joinToString(", "),
                            ),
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
                                text = stringResource(R.string.android_guard_protected_listeners_upper),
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
                                    text = stringResource(R.string.android_guard_active_upper),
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
                    preview.blockReason?.let { reason ->
                        Text(text = reason, style = type.bodySm, color = colors.textSecondary)
                    }
                }
            }

            if (dropMode == PendingDropMode.UnstarAndHide) {
                Text(
                    text = withOneStarWarning(stringResource(R.string.guard_protected_body), oneStarMayDelete),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }
        }
    }
}

@Composable
private fun withOneStarWarning(body: String, mayDelete: Boolean): String =
    if (mayDelete) "$body ${stringResource(R.string.guard_one_star_may_delete)}" else body

/** What is found scrolls, the buttons below it keep their place at the lower edge. */
@Composable
private fun RemovalContent(actions: @Composable () -> Unit, findings: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .navigationBarsPadding()
            .imePadding()
            .padding(horizontal = 24.dp)
            .padding(bottom = 32.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Column(
            modifier = Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(16.dp),
            content = findings,
        )
        actions()
    }
}

@Composable
private fun CheckingMark() {
    val colors = LocalSoulbeetColors.current
    CircularProgressIndicator(
        modifier = Modifier.size(24.dp),
        strokeWidth = 2.dp,
        color = colors.leafText,
        trackColor = colors.surfaceHighest,
    )
}

/**
 * Cancel and the button that removes. Both have the room of everything they can say from the start:
 * Cancel never moves, and nothing else comes to its place when the check answers.
 *
 * @param offers everything the second button can offer.
 * @param label what it offers now. Its room stays empty without.
 */
@Composable
private fun RemovalActions(
    offers: List<String>,
    label: String?,
    checking: Boolean,
    destructive: Boolean,
    busy: Boolean = false,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val cancel = stringResource(R.string.android_common_cancel)
    val close = stringResource(R.string.android_common_close)
    val deleting = stringResource(R.string.android_common_deleting)
    val applying = stringResource(R.string.modal_applying)
    HorizontalDivider(color = colors.borderSubtle)
    EqualWidthActions(fillWidth = true, reverseWhenStacked = true) {
        TextButton(onClick = onDismiss, modifier = Modifier.heightIn(min = 48.dp)) {
            ChangingWords(
                words = listOf(cancel, close),
                // A deletion that runs is not called off by leaving.
                showing = if (busy || (label == null && !checking)) close else cancel,
                style = type.body.copy(color = colors.textSecondary),
            )
        }
        Button(
            onClick = onConfirm,
            enabled = !busy && label != null,
            shape = SoulbeetShapes.full,
            colors = ButtonDefaults.buttonColors(
                containerColor = if (destructive) colors.crimsonSolid else colors.accentSolid,
                contentColor = colors.textPrimary,
            ),
            contentPadding = PaddingValues(10.dp),
            modifier = Modifier
                .then(if (label == null) Modifier.alpha(0f).clearAndSetSemantics {} else Modifier)
                .widthIn(min = 192.dp)
                .heightIn(min = 48.dp),
        ) {
            ChangingWords(
                words = offers + deleting + applying,
                showing = when {
                    label == null -> ""
                    !busy -> label
                    destructive -> deleting
                    else -> applying
                },
                style = type.body.copy(textAlign = TextAlign.Center),
            )
        }
    }
}

/** The width of the longest word in [texts]. */
@Composable
private fun longestWord(texts: List<String>, style: TextStyle): Dp {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    return remember(measurer, density, texts, style) {
        val widest = texts.flatMap { it.split(' ') }.distinct()
            .maxOf { measurer.measure(it, style, softWrap = false, density = density).size.width }
        with(density) { widest.toDp() }
    }
}

/** Without hyphens the end of a word that is wider than the row stands alone in the next one. */
private fun TextStyle.hyphenated(ifNeeded: Boolean): TextStyle =
    if (ifNeeded) copy(hyphens = Hyphens.Auto, lineBreak = LineBreak.Heading) else this

/**
 * The mark goes above when the longest word of any of [headings] has no room beside it, so that it
 * stays where it is while the heading changes. Without [mark] something is still being checked.
 */
@Composable
private fun RemovalHeading(
    headings: List<Int>,
    heading: Int,
    subject: String,
    mark: ImageVector?,
    destructive: Boolean,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val widest = longestWord(headings.map { stringResource(it) }, type.titleMd)
    val circle: @Composable () -> Unit = {
        Box(
            modifier = Modifier
                .size(44.dp)
                .clip(CircleShape)
                .background(if (destructive) colors.crimsonSurface else colors.leafSurface),
            contentAlignment = Alignment.Center,
        ) {
            if (mark == null) {
                CheckingMark()
            } else {
                Icon(mark, contentDescription = null, tint = if (destructive) colors.crimsonText else colors.leafText)
            }
        }
    }
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val room = maxWidth
        val words: @Composable () -> Unit = {
            Text(
                text = stringResource(heading),
                style = type.titleMd.hyphenated(widest > room),
                color = colors.textPrimary,
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            )
            Text(
                text = subject,
                style = type.bodySm,
                color = colors.textSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (widest <= room - 56.dp) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                circle()
                Column(Modifier.weight(1f)) { words() }
            }
        } else {
            Column {
                circle()
                Spacer(Modifier.height(8.dp))
                words()
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun RemovalCount(label: Int, count: String, color: Color) {
    val type = LocalSoulbeetTypography.current
    val words = stringResource(label)
    val widest = longestWord(listOf(words), type.bodySm)
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val style = type.bodySm.hyphenated(widest > maxWidth)
        // The count goes below when the longest word has no room beside it.
        FlowRow(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(words, modifier = Modifier.weight(1f), style = style, color = color)
            Text(count, style = type.monoSm, color = color, maxLines = 1, softWrap = false)
        }
    }
}

private fun formatAlbumBytes(bytes: Long): String {
    val kb = 1024.0
    val mb = kb * 1024.0
    val gb = mb * 1024.0
    val b = bytes.toDouble()
    val locale = Locale.getDefault()
    return when {
        b >= gb -> String.format(locale, "%.2f GB", b / gb)
        b >= mb -> String.format(locale, "%.1f MB", b / mb)
        b >= kb -> String.format(locale, "%.0f KB", b / kb)
        else -> "$bytes B"
    }
}

/**
 * Confirmation bottom sheet shown before deleting an album from disk and Beets.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AlbumDeleteGuardSheet(
    deletion: AlbumDeletionUi,
    oneStarMayDelete: Boolean,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    // Null while the server checks the album. Nothing can be confirmed before.
    val preview = deletion.preview
    val isDestructive = preview != null && (preview.isDeleteAll || preview.isPartialDelete)
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceHigh,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        RemovalContent(
            actions = {
                val deleteAlbum = stringResource(R.string.android_library_delete_album)
                val hide = stringResource(R.string.guard_hide_from_mixes)
                RemovalActions(
                    // Up to three digits, which differ in width.
                    offers = listOf(deleteAlbum, hide) + (1..9).map {
                        pluralStringResource(R.plurals.android_plural_delete_tracks, it * 111, it * 111)
                    },
                    label = when {
                        preview == null || preview.isHardBlocked -> null
                        preview.isDeleteAll -> deleteAlbum
                        preview.isPartialDelete -> pluralStringResource(
                            R.plurals.android_plural_delete_tracks,
                            preview.removableTracks,
                            preview.removableTracks,
                        )
                        else -> hide
                    },
                    checking = preview == null,
                    destructive = isDestructive,
                    busy = deletion.busy,
                    onDismiss = onDismiss,
                    onConfirm = onConfirm,
                )
            },
        ) {
            val looking = deletion.looking
            val album = preview?.albumName ?: deletion.albumName
            val artist = preview?.artist ?: deletion.artist
            RemovalHeading(
                headings = listOf(
                    R.string.guard_checking_album,
                    R.string.android_guard_album_delete_all_title,
                    R.string.android_guard_album_delete_partial_title,
                    R.string.android_guard_album_shared_title,
                    R.string.android_guard_album_unavailable_title,
                ),
                heading = when {
                    preview == null || looking -> R.string.guard_checking_album
                    preview.isDeleteAll -> R.string.android_guard_album_delete_all_title
                    preview.isPartialDelete -> R.string.android_guard_album_delete_partial_title
                    preview.isProtectAll -> R.string.android_guard_album_shared_title
                    else -> R.string.android_guard_album_unavailable_title
                },
                subject = if (artist.isNotBlank()) "$album · $artist" else album,
                mark = when {
                    preview == null || looking -> null
                    isDestructive -> Icons.Filled.DeleteOutline
                    else -> Icons.Filled.Shield
                },
                destructive = isDestructive,
            )

            if (preview == null) {
                Box {
                    // The room of what an album of one listener gets, so that the heading stays.
                    Column(
                        modifier = Modifier.alpha(0f).clearAndSetSemantics {},
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_guard_album_delete_all_body, "00", "00", " (000.0 MB)"),
                            style = type.bodySm,
                        )
                        Box(Modifier.padding(14.dp)) {
                            RemovalCount(R.string.android_guard_row_perm_delete, "00 (000.0 MB)", colors.crimsonText)
                        }
                    }
                    Text(
                        text = stringResource(R.string.guard_checking_album_body),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
                return@RemovalContent
            }
            if (looking) {
                Box {
                    Column(
                        modifier = Modifier.alpha(0f).clearAndSetSemantics {},
                        verticalArrangement = Arrangement.spacedBy(16.dp),
                    ) { AlbumDeletionFindings(preview, oneStarMayDelete) }
                    Text(
                        text = stringResource(R.string.guard_album_still_checking),
                        style = type.bodySm,
                        color = colors.textSecondary,
                        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                    )
                }
            } else {
                AlbumDeletionFindings(preview, oneStarMayDelete)
            }
        }
    }
}

/** What the check of an album found. */
@Composable
private fun AlbumDeletionFindings(preview: AlbumDeleteGuardPreviewUi, oneStarMayDelete: Boolean) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sizeSuffix = if (preview.deletableBytes > 0L) " (${formatAlbumBytes(preview.deletableBytes)})" else ""
    val bodyCopy = when {
        preview.isDeleteAll -> stringResource(
            R.string.android_guard_album_delete_all_body,
            preview.removableTracks.toString(),
            preview.totalTracks.toString(),
            sizeSuffix,
        )
        preview.isPartialDelete -> stringResource(
            R.string.android_guard_album_delete_partial_body,
            preview.removableTracks.toString(),
            preview.totalTracks.toString(),
            sizeSuffix,
        )
        preview.isProtectAll -> pluralStringResource(
            R.plurals.guard_album_protected_body,
            preview.totalTracks,
            preview.totalTracks,
        )
        else -> stringResource(R.string.android_guard_album_blocked_body)
    }
    Text(
        text = withOneStarWarning(
            bodyCopy,
            oneStarMayDelete && (preview.isProtectAll || preview.protectedTracks > 0),
        ),
        style = type.bodySm,
        color = colors.textSecondary,
    )

    // Hiding an album applies to every track, even those unavailable for deletion.
    if (!preview.isProtectAll) {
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
                    RemovalCount(R.string.android_guard_row_perm_delete, "${preview.deletableTracks}$sizeSuffix", colors.crimsonText)
                }
                if (preview.pendingDiscoveryTracks > 0) {
                    RemovalCount(R.string.android_guard_row_drop_staging, "${preview.pendingDiscoveryTracks}", colors.textPrimary)
                }
                if (preview.protectedTracks > 0) {
                    RemovalCount(R.string.android_guard_row_kept_hide, "${preview.protectedTracks}", colors.leafText)
                }
                if (preview.hardBlockedTracks > 0) {
                    RemovalCount(R.string.android_guard_row_unavailable, "${preview.hardBlockedTracks}", colors.textMuted)
                }
            }
        }
    }

    if (preview.ownPlaylists.isNotEmpty()) {
        Text(
            text = stringResource(
                R.string.android_guard_in_playlists,
                preview.ownPlaylists.joinToString(", "),
            ),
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
                    text = stringResource(R.string.android_guard_protected_listeners_upper),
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
}
