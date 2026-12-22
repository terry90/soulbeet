package org.soulbeet.app.ui.screens

import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.AutoAwesome
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Explore
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.rounded.Schedule
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.launch
import org.soulbeet.app.AppUiState
import org.soulbeet.app.InlineMixPreviewUi
import org.soulbeet.app.R
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.data.CoarseLocationProvider
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.ContextualMixTrackUi
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.FavoriteEraPortraitUi
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.HourWindowUi
import org.soulbeet.app.data.LivingMixFilterTab
import org.soulbeet.app.data.NotSaved
import org.soulbeet.app.data.RisingArtistPortraitUi
import org.soulbeet.app.data.SaveVibeMixRequestUi
import org.soulbeet.app.data.UserCultureProfileUi
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibePresetUi
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.WeatherConditionUi
import org.soulbeet.app.data.decadeDisplayLabel
import org.soulbeet.app.data.moodTrouble
import org.soulbeet.app.data.partitionDiscoverMixes
import org.soulbeet.app.data.rollingMixFor
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.DailyMixSleeveCard
import org.soulbeet.app.ui.components.MixSleeveBackdrop
import org.soulbeet.app.ui.components.MixSleeveCard
import org.soulbeet.app.ui.components.MixSleeveLayout
import org.soulbeet.app.ui.components.PreparingStatusChip
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.SheetContent
import org.soulbeet.app.ui.components.SlimSeasonalHeroStrip
import org.soulbeet.app.ui.components.TextFieldDialogProperties
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.mixSleeveSpecFor
import org.soulbeet.app.ui.components.normalizeMixSlug
import org.soulbeet.app.ui.components.tabListPadding
import org.soulbeet.app.ui.components.textFieldDialogWidth
import org.soulbeet.app.ui.localizedDiscoverUpdatedLabel
import org.soulbeet.app.ui.localizedDiscoveryProfileLabel
import org.soulbeet.app.ui.localizedLabel
import org.soulbeet.app.ui.localizedMixSleeveTag
import org.soulbeet.app.ui.localizedMixTitle
import org.soulbeet.app.ui.localizedPreparationStatusLabel
import org.soulbeet.core.FfiTrack
import java.time.Instant
import java.util.Locale
import kotlin.math.roundToInt

internal enum class DailyMixTab {
    CORE,
    SPECIALTY,
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun DiscoverScreen(
    state: AppUiState,
    artAuthority: String,
    bottomContentPadding: PaddingValues,
    onOpenMix: (ContextualMixUi) -> Unit,
    onPlayMix: (ContextualMixUi) -> Unit,
    onRefreshDiscover: () -> Unit,
    onPreviewTriageCard: (TriageCardItem) -> Unit,
    onKeepTriageCard: (TriageCardItem) -> Unit,
    onDropTriageCard: (TriageCardItem) -> Unit,
    onOpenCultureEditor: () -> Unit,
    onDismissCultureEditor: () -> Unit,
    onSaveCultureProfile: (homeCountry: String?, ratio: Float, weatherCity: String?) -> Unit,
    onRetryCultureProfile: () -> Unit,
    onOpenAllMoments: () -> Unit,
    onDismissAllMoments: () -> Unit,
    onOpenTimeCapsules: () -> Unit,
    onDismissTimeCapsules: () -> Unit,
    onLoadInlineMixPreview: (ContextualMixUi) -> Unit,
    onPlayMixTrackAt: (ContextualMixUi, List<FfiTrack>, Int) -> Unit,
    onStarTrack: (FfiTrack) -> Unit,
    onAddToPlaylist: (FfiTrack) -> Unit,
    onShareTrack: (FfiTrack) -> Unit,
    onDismissNotice: () -> Unit,
    liveWeatherLocationEnabled: Boolean,
    onToggleLiveWeatherLocation: (Boolean) -> Unit,
    onShowMessage: (String) -> Unit,
    vibeState: VibeStudioUiState = VibeStudioUiState(),
    onSelectDiscoverMode: (DiscoverStudioMode) -> Unit = {},
    onApplyMoodPreset: (VibePresetUi) -> Unit = {},
    onQuickPlayMoodPreset: (VibePresetUi) -> Unit = {},
    onUpdateMoodFilter: (VibeFilterUi) -> Unit = {},
    onResetMoodFilter: () -> Unit = {},
    onPlayMoodPreviewTrack: (ContextualMixTrackUi) -> Unit = {},
    onClearTuningLivingMix: () -> Unit = {},
    onDismissLivingMixEditor: () -> Unit = {},
    onSaveVibeAsLivingMix: (SaveVibeMixRequestUi) -> Unit = {},
    onUpdateExistingLivingMix: (
        ContextualMixDefinitionUi,
        String,
        String?,
        HourWindowUi?,
        List<Int>,
        List<WeatherConditionUi>,
        String?,
    ) -> Unit = { _, _, _, _, _, _, _ -> },
    onSelectLivingMixFilterTab: (LivingMixFilterTab) -> Unit = {},
    onPlayLivingMixDefinition: (ContextualMixDefinitionUi) -> Unit = {},
    onToggleLivingMixEnabled: (ContextualMixDefinitionUi, Boolean) -> Unit = { _, _ -> },
    onDuplicateLivingMix: (ContextualMixDefinitionUi) -> Unit = {},
    onEditLivingMix: (ContextualMixDefinitionUi) -> Unit = {},
    onTuneLivingMix: (ContextualMixDefinitionUi) -> Unit = {},
    onDeleteLivingMix: (ContextualMixDefinitionUi) -> Unit = {},
    onJumpYourSoundEra: (FavoriteEraPortraitUi) -> Unit = {},
    onJumpYourSoundStyle: (String) -> Unit = {},
    onClickRisingArtist: (RisingArtistPortraitUi) -> Unit = {},
    onRetryLivingMixDefinitions: () -> Unit = {},
    onRetryYourSoundPortrait: () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val context = LocalContext.current

    val locationPermissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            onToggleLiveWeatherLocation(true)
        } else {
            onToggleLiveWeatherLocation(false)
            onShowMessage(context.getString(R.string.android_discover_location_denied))
        }
    }

    val sections = remember(state.contextualMixes) {
        partitionDiscoverMixes(state.contextualMixes)
    }

    var dailyMixTab by remember { mutableStateOf(DailyMixTab.CORE) }
    val effectiveDailyTab = when {
        dailyMixTab == DailyMixTab.SPECIALTY && sections.specialtyDailyMixes.isNotEmpty() -> DailyMixTab.SPECIALTY
        sections.coreDailyMixes.isNotEmpty() -> DailyMixTab.CORE
        sections.specialtyDailyMixes.isNotEmpty() -> DailyMixTab.SPECIALTY
        else -> DailyMixTab.CORE
    }
    val shownDailyMixes = if (effectiveDailyTab == DailyMixTab.SPECIALTY) {
        sections.specialtyDailyMixes
    } else {
        sections.coreDailyMixes
    }

    var skippedTriageIds by remember { mutableStateOf(emptySet<String>()) }
    val unskippedDeck = remember(state.triageDeck, skippedTriageIds) {
        state.triageDeck.filterNot { it.discovery.id in skippedTriageIds }
            .ifEmpty { state.triageDeck }
    }
    val topTriageCard = remember(unskippedDeck, state.playback.currentTrackId) {
        state.playback.currentTrackId?.let { curId ->
            unskippedDeck.firstOrNull { it.discovery.songId == curId }
        } ?: unskippedDeck.firstOrNull()
    }

    val updatedLabel = localizedDiscoverUpdatedLabel(
        updatedAtMs = state.lastDiscoveryUpdatedMs,
        isRefreshing = state.isRefreshingDiscovery,
        isOfflineOnly = state.config.offlineOnly,
    )

    val localShort = stringResource(R.string.android_discover_local_short)
    val tastePillText = run {
        val profile = state.cultureProfile
        if (profile != null) {
            val country = profile.homeCountry?.trim()?.takeIf { it.isNotEmpty() }?.uppercase(Locale.ROOT)
                ?: profile.inferredAreaWeights.maxByOrNull { it.second }?.first?.trim()?.uppercase(Locale.ROOT)
                ?: localShort
            val ratioPct = (profile.localCultureRatio * 100f).roundToInt().coerceIn(0, 100)
            stringResource(R.string.android_discover_taste_weather_pill, country, ratioPct.toString())
        } else {
            stringResource(R.string.android_discover_taste_weather)
        }
    }

    val listState = rememberLazyListState()
    val scope = rememberCoroutineScope()
    LazyColumn(
        state = listState,
        modifier = modifier.fillMaxSize(),
        contentPadding = bottomContentPadding.tabListPadding(),
        verticalArrangement = Arrangement.spacedBy(24.dp),
    ) {
        // Consolidated Discover Header
        item(key = "discover_header") {
            FlowRow(
                modifier = Modifier
                    .animateItem()
                    .fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Column(
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                    modifier = Modifier
                        .padding(end = 8.dp)
                        .align(Alignment.CenterVertically),
                ) {
                    Text(
                        text = stringResource(R.string.android_nav_discover),
                        style = type.titleLg,
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = updatedLabel,
                        style = type.monoXs,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }

                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Surface(
                        onClick = onOpenCultureEditor,
                        color = colors.accentSurface,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
                        modifier = Modifier
                            .weight(1f, fill = false)
                            .heightIn(min = 48.dp),
                    ) {
                        Row(
                            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Tune,
                                contentDescription = null,
                                tint = colors.accentText,
                                modifier = Modifier.size(16.dp),
                            )
                            Text(
                                text = tastePillText,
                                style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                color = colors.accentText,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }

                    Surface(
                        onClick = onRefreshDiscover,
                        enabled = !state.isRefreshingDiscovery,
                        color = colors.surface,
                        shape = CircleShape,
                        border = BorderStroke(1.dp, colors.borderDefault),
                        modifier = Modifier.size(48.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            if (state.isRefreshingDiscovery) {
                                CircularProgressIndicator(
                                    color = colors.leafSolid,
                                    strokeWidth = 2.dp,
                                    modifier = Modifier.size(18.dp),
                                )
                            } else {
                                Icon(
                                    imageVector = Icons.Filled.Refresh,
                                    contentDescription = stringResource(R.string.android_discover_refresh_cd),
                                    tint = colors.textPrimary,
                                    modifier = Modifier.size(20.dp),
                                )
                            }
                        }
                    }
                }
            }
        }

        // Segmented Discover Studio Mode Bar (For You default so basic users see familiar Discover right away)
        item(key = "discover_mode_bar") {
            LazyRow(
                modifier = Modifier
                    .animateItem()
                    .fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                items(DiscoverStudioMode.entries, key = { it.name }) { mode ->
                    val selected = vibeState.discoverMode == mode
                    Surface(
                        onClick = { onSelectDiscoverMode(mode) },
                        color = if (selected) colors.leafSurface else colors.surfaceLow,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(
                            1.dp,
                            if (selected) colors.leafText.copy(alpha = 0.45f) else colors.borderDefault,
                        ),
                        modifier = Modifier.heightIn(min = 44.dp),
                    ) {
                        Box(
                            modifier = Modifier.padding(horizontal = 14.dp, vertical = 9.dp),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = mode.localizedLabel(),
                                style = type.bodySm.copy(
                                    fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                                ),
                                color = if (selected) colors.leafText else colors.textSecondary,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
            }
        }

        if (vibeState.discoverMode == DiscoverStudioMode.PLAY_A_MOOD) {
            item(key = "discover_play_a_mood") {
                PlayAMoodView(
                    vibeState = vibeState,
                    stage = vibeState.moodStage(state.config.moodTrouble()),
                    artAuthority = artAuthority,
                    onApplyPreset = onApplyMoodPreset,
                    onPlayPreset = onQuickPlayMoodPreset,
                    onUpdateFilter = onUpdateMoodFilter,
                    onResetFilter = onResetMoodFilter,
                    onPlaySample = onPlayMoodPreviewTrack,
                    onSaveAsNew = onClearTuningLivingMix,
                    onRowAboveClosed = { height -> listState.dispatchRawDelta(-height.toFloat()) },
                    modifier = Modifier.animateItem(),
                )
            }
        } else if (vibeState.discoverMode == DiscoverStudioMode.LIVING_MIXES) {
            item(key = "discover_living_mixes") {
                LivingMixesView(
                    vibeState = vibeState,
                    isOfflineOnly = state.config.offlineOnly,
                    isAdmin = state.isAdmin,
                    onSelectFilterTab = onSelectLivingMixFilterTab,
                    onNewMix = { onSelectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD) },
                    onPlayMix = onPlayLivingMixDefinition,
                    onToggleEnabled = onToggleLivingMixEnabled,
                    onDuplicateMix = onDuplicateLivingMix,
                    onEditMix = onEditLivingMix,
                    onTuneMix = { mix ->
                        onTuneLivingMix(mix)
                        // The line that says which mix is changed stands at the top.
                        scope.launch { listState.scrollToItem(0) }
                    },
                    onDeleteMix = onDeleteLivingMix,
                    onRetryLoad = onRetryLivingMixDefinitions,
                    modifier = Modifier.animateItem(),
                )
            }
        } else if (vibeState.discoverMode == DiscoverStudioMode.YOUR_SOUND) {
            item(key = "discover_your_sound") {
                YourSoundView(
                    vibeState = vibeState,
                    isOfflineOnly = state.config.offlineOnly,
                    artAuthority = artAuthority,
                    onOpenPlayAMood = { onSelectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD) },
                    onJumpToEra = onJumpYourSoundEra,
                    onJumpToStyle = onJumpYourSoundStyle,
                    onClickRisingArtist = onClickRisingArtist,
                    onRetryLoad = onRetryYourSoundPortrait,
                    modifier = Modifier.animateItem(),
                )
            }
        } else {
        // Section 1: Right Now
        if (sections.seasonalHero != null || sections.topRightNowMoments.isNotEmpty()) {
            item(key = "section_right_now") {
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
                        DiscoverZoneHeading(
                            eyebrow = "01",
                            title = stringResource(R.string.android_home_right_now),
                            modifier = Modifier.weight(1f),
                        )
                        if (sections.allActiveMoments.isNotEmpty()) {
                            Surface(
                                onClick = onOpenAllMoments,
                                color = colors.surfaceLow,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.borderDefault),
                                modifier = Modifier.heightIn(min = 48.dp),
                            ) {
                                Row(
                                    modifier = Modifier.padding(start = 12.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    Text(
                                        text = stringResource(
                                            R.string.android_discover_all_moments_count,
                                            sections.allActiveMoments.size,
                                        ),
                                        style = type.bodySm.copy(fontWeight = FontWeight.Medium),
                                        color = colors.textSecondary,
                                        maxLines = 1,
                                        softWrap = false,
                                    )
                                    Icon(
                                        imageVector = Icons.AutoMirrored.Filled.KeyboardArrowRight,
                                        contentDescription = null,
                                        tint = colors.textMuted,
                                        modifier = Modifier.size(18.dp),
                                    )
                                }
                            }
                        }
                    }

                    sections.seasonalHero?.let { hero ->
                        SlimSeasonalHeroStrip(
                            mix = hero,
                            isActive = isActiveMixSlug(state.activePlayingMixSlug, hero.slug),
                            onOpenDetail = { onOpenMix(hero) },
                            onPlay = { onPlayMix(hero) },
                        )
                    }

                    if (sections.topRightNowMoments.isNotEmpty()) {
                        LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            itemsIndexed(
                                sections.topRightNowMoments,
                                key = { idx, mix -> "rn_${idx}_${mix.slug}" },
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
        }

        // Section 2: Your Sound (Daily Mixes + Fresh Discovery)
        item(key = "section_your_sound") {
            val isLibraryReady = state.hasLoadedLibrarySnapshot && !state.isCompletingInitialSync
            val showPendingCount = isLibraryReady || state.triageDeck.isNotEmpty()
            Column(
                modifier = Modifier
                    .animateItem()
                    .fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                DiscoverZoneHeading(eyebrow = "02", title = stringResource(R.string.android_discover_mode_your_sound))

                // 2a. Daily Mixes (silently omitted when empty)
                if (sections.hasDailyMixes) {
                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_home_daily_mixes),
                            style = type.body.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.textSecondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier
                                .align(Alignment.CenterVertically)
                                .padding(end = 8.dp),
                        )
                        if (sections.specialtyDailyMixes.isNotEmpty() && sections.coreDailyMixes.isNotEmpty()) {
                            DailyMixSegmentedSwitch(
                                selected = effectiveDailyTab,
                                specialtyCount = sections.specialtyDailyMixes.size,
                                onSelect = { dailyMixTab = it },
                                modifier = Modifier.align(Alignment.CenterVertically),
                            )
                        }
                    }

                    LazyRow(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        itemsIndexed(
                            shownDailyMixes,
                            key = { idx, mix -> "dm_${idx}_${mix.slug}" },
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

                // 2b. Fresh Discovery (Compact Triage Strip + 3 Rolling Mini-Sleeves)
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = stringResource(R.string.android_discover_fresh_discovery),
                        style = type.body.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Surface(
                        color = colors.surfaceLow,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Text(
                            text = when {
                                showPendingCount -> stringResource(
                                    R.string.android_discover_pending_upper,
                                    state.triageDeck.size,
                                )
                                state.isCompletingInitialSync -> stringResource(R.string.android_discover_syncing_upper)
                                else -> stringResource(R.string.android_discover_loading_upper)
                            },
                            style = type.monoXs,
                            color = colors.textMuted,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                        )
                    }
                }

                if (!isLibraryReady && topTriageCard == null) {
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(16.dp),
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            CircularProgressIndicator(
                                color = colors.accentText,
                                strokeWidth = 2.dp,
                                modifier = Modifier.size(20.dp),
                            )
                            Text(
                                text = if (state.isCompletingInitialSync) {
                                    stringResource(R.string.android_discover_syncing_tracks)
                                } else {
                                    stringResource(R.string.android_discover_loading_tracks)
                                },
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                } else if (topTriageCard == null) {
                    val waiting = !state.config.offlineOnly && !state.isRefreshingDiscovery &&
                        sections.rollingMixes.isNotEmpty() && sections.rollingMixes.all {
                            it.trackCount == 0 && it.preparationState == "pending" && it.preparationPhase == null
                        }
                    Surface(
                        color = colors.surface,
                        shape = SoulbeetShapes.md,
                        border = BorderStroke(1.dp, colors.borderSubtle),
                    ) {
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Text(
                                text = stringResource(
                                    if (waiting) R.string.android_mix_awaiting_title else R.string.android_common_all_caught_up,
                                ),
                                style = type.body.copy(fontWeight = FontWeight.SemiBold),
                                color = colors.textPrimary,
                            )
                            Text(
                                text = stringResource(
                                    if (waiting) R.string.android_mix_awaiting_body else R.string.android_discover_all_reviewed,
                                ),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                    }
                } else {
                    val isCardBusy = topTriageCard.discovery.id in state.inFlightTriageIds ||
                        (topTriageCard.discovery.songId != null && topTriageCard.discovery.songId in state.inFlightTriageIds)
                    val isPlayingCard = topTriageCard.discovery.songId != null &&
                        state.playback.currentTrackId == topTriageCard.discovery.songId &&
                        state.playback.isPlaying
                    CompactTriageStrip(
                        item = topTriageCard,
                        mix = sections.rollingMixes.rollingMixFor(
                            topTriageCard.discovery.profileSlug,
                            topTriageCard.discovery.mixSlug,
                        ),
                        artAuthority = artAuthority,
                        isPlaying = isPlayingCard,
                        isActionInFlight = isCardBusy,
                        canSkip = state.triageDeck.size > 1,
                        onPreview = { onPreviewTriageCard(topTriageCard) },
                        onDrop = { onDropTriageCard(topTriageCard) },
                        onKeep = { onKeepTriageCard(topTriageCard) },
                        onSkip = {
                            if (state.triageDeck.size <= 1) return@CompactTriageStrip
                            val nextSkipped = if (unskippedDeck.size <= 1) {
                                emptySet()
                            } else {
                                skippedTriageIds + topTriageCard.discovery.id
                            }
                            skippedTriageIds = nextSkipped
                            val nextPool = state.triageDeck.filterNot { it.discovery.id in nextSkipped }
                                .ifEmpty { state.triageDeck }
                            val nextCard = nextPool.firstOrNull { it.discovery.id != topTriageCard.discovery.id }
                                ?: nextPool.firstOrNull()
                            if (isPlayingCard && nextCard != null) {
                                onPreviewTriageCard(nextCard)
                            }
                        },
                    )
                }

                // 3 Compact Rolling Mini-Sleeves (Fresh Picks, Comfort Zone, Deep Cuts)
                if (sections.rollingMixes.isNotEmpty()) {
                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        sections.rollingMixes.forEach { mix ->
                            RollingMiniSleeveRow(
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

        // Section 3: From Your Vault
        if (sections.hasVaultContent) {
            item(key = "section_vault") {
                Column(
                    modifier = Modifier
                        .animateItem()
                        .fillMaxWidth(),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    DiscoverZoneHeading(eyebrow = "03", title = stringResource(R.string.android_discover_from_vault))

                    val topVaultMixes = listOfNotNull(sections.forgottenGems, sections.freshArrivals)
                    if (topVaultMixes.isNotEmpty()) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            topVaultMixes.forEach { mix ->
                                val shortDesc = if (normalizeMixSlug(mix.slug) == "forgotten_gems") {
                                    stringResource(R.string.android_discover_vault_forgotten)
                                } else {
                                    stringResource(R.string.android_discover_vault_fresh)
                                }
                                VaultSleeveCard(
                                    mix = mix,
                                    shortSubtitle = shortDesc,
                                    isActive = isActiveMixSlug(state.activePlayingMixSlug, mix.slug),
                                    onOpenDetail = { onOpenMix(mix) },
                                    onPlayClick = { onPlayMix(mix) },
                                    modifier = Modifier.weight(1f),
                                )
                            }
                        }
                    }

                    if (sections.qualifyingDecades.isNotEmpty()) {
                        TimeCapsulesHubCard(
                            decades = sections.qualifyingDecades,
                            onClick = onOpenTimeCapsules,
                        )
                    }
                }
            }
        }
        }
    }

    // Taste & Weather Dialog (replaces bottom TasteDnaCard)
    if (state.showCultureEditor) {
        TasteAndWeatherDialog(
            profile = state.cultureProfile,
            hasLoadedCultureProfile = state.hasLoadedCultureProfile,
            isOfflineOnly = state.config.offlineOnly,
            liveWeatherLocationEnabled = liveWeatherLocationEnabled,
            onToggleLiveWeatherLocation = { enabled ->
                if (!enabled) {
                    onToggleLiveWeatherLocation(false)
                } else if (CoarseLocationProvider.hasCoarseLocationPermission(context)) {
                    onToggleLiveWeatherLocation(true)
                } else {
                    locationPermissionLauncher.launch(Manifest.permission.ACCESS_COARSE_LOCATION)
                }
            },
            onRetry = onRetryCultureProfile,
            onDismiss = onDismissCultureEditor,
            onSave = onSaveCultureProfile,
        )
    }

    // All Moments Bottom Sheet (with track preview below inside the same sheet)
    if (state.showAllMomentsSheet && sections.allActiveMoments.isNotEmpty()) {
        AllMomentsSheet(
            allMoments = sections.allActiveMoments,
            featuredSlugs = remember(sections.topRightNowMoments) {
                sections.topRightNowMoments.map { normalizeMixSlug(it.slug) }.toSet()
            },
            preview = state.inlineMixPreview,
            state = state,
            artAuthority = artAuthority,
            onSelectMoment = onLoadInlineMixPreview,
            onPlayMix = onPlayMix,
            onPlayTrackAt = onPlayMixTrackAt,
            onStarTrack = onStarTrack,
            onAddToPlaylist = onAddToPlaylist,
            onShareTrack = onShareTrack,
            onDismiss = onDismissAllMoments,
            onDismissNotice = onDismissNotice,
        )
    }

    // Time Capsules Bottom Sheet (with track preview below inside the same sheet)
    if (state.showTimeCapsulesSheet && sections.qualifyingDecades.isNotEmpty()) {
        TimeCapsulesSheet(
            decades = sections.qualifyingDecades,
            preview = state.inlineMixPreview,
            state = state,
            artAuthority = artAuthority,
            onSelectDecade = onLoadInlineMixPreview,
            onPlayMix = onPlayMix,
            onPlayTrackAt = onPlayMixTrackAt,
            onStarTrack = onStarTrack,
            onAddToPlaylist = onAddToPlaylist,
            onShareTrack = onShareTrack,
            onDismiss = onDismissTimeCapsules,
            onDismissNotice = onDismissNotice,
        )
    }

    if (vibeState.showSaveMixSheet || vibeState.editingMix != null) {
        // What was typed for one mix never shows up in the sheet of another.
        key(vibeState.editingMix?.slug) {
            SaveLivingMixSheet(
                editingMix = vibeState.editingMix,
                defaultTitle = vibeState.moodPreview.response?.generatedTitle?.takeIf { it.isNotBlank() }
                    ?: vibeState.filter.suggestedTitle(),
                activeFilter = vibeState.filter,
                isSaving = vibeState.saveMixInFlight,
                errorMessage = when (vibeState.saveMixFailed) {
                    NotSaved.REFUSED -> stringResource(R.string.vibe_mood_save_refused)
                    NotSaved.FAILED -> stringResource(R.string.vibe_mood_save_failed)
                    null -> null
                },
                onDismiss = onDismissLivingMixEditor,
                onSaveNew = onSaveVibeAsLivingMix,
                onUpdateExisting = onUpdateExistingLivingMix,
            )
        }
    }
}

@Composable
private fun DiscoverZoneHeading(
    eyebrow: String,
    title: String,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        modifier = modifier,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = eyebrow,
            style = type.monoXs,
            color = colors.textMuted,
            maxLines = 1,
            softWrap = false,
        )
        Text(
            text = title,
            style = type.titleMd,
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
internal fun DailyMixSegmentedSwitch(
    selected: DailyMixTab,
    specialtyCount: Int,
    onSelect: (DailyMixTab) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        modifier = modifier,
        color = colors.surfaceLow,
        shape = SoulbeetShapes.full,
        border = BorderStroke(1.dp, colors.borderDefault),
    ) {
        Row(
            modifier = Modifier.padding(3.dp),
            horizontalArrangement = Arrangement.spacedBy(2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            val coreSelected = selected == DailyMixTab.CORE
            Surface(
                onClick = { onSelect(DailyMixTab.CORE) },
                color = if (coreSelected) colors.surfaceHighest else Color.Transparent,
                shape = SoulbeetShapes.full,
                border = if (coreSelected) BorderStroke(1.dp, colors.borderStrong) else null,
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_discover_daily_core),
                        style = type.bodySm.copy(
                            fontWeight = if (coreSelected) FontWeight.SemiBold else FontWeight.Medium,
                        ),
                        color = if (coreSelected) colors.textPrimary else colors.textMuted,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            val specSelected = selected == DailyMixTab.SPECIALTY
            Surface(
                onClick = { onSelect(DailyMixTab.SPECIALTY) },
                color = if (specSelected) colors.surfaceHighest else Color.Transparent,
                shape = SoulbeetShapes.full,
                border = if (specSelected) BorderStroke(1.dp, colors.borderStrong) else null,
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                ) {
                    Text(
                        text = stringResource(R.string.android_discover_daily_specialty, specialtyCount),
                        style = type.bodySm.copy(
                            fontWeight = if (specSelected) FontWeight.SemiBold else FontWeight.Medium,
                        ),
                        color = if (specSelected) colors.textPrimary else colors.textMuted,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@Composable
internal fun CompactTriageStrip(
    item: TriageCardItem,
    artAuthority: String,
    isPlaying: Boolean,
    isActionInFlight: Boolean,
    canSkip: Boolean,
    onPreview: () -> Unit,
    onDrop: () -> Unit,
    onKeep: () -> Unit,
    onSkip: () -> Unit,
    mix: ContextualMixUi? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val haptics = LocalHapticFeedback.current
    val fontScale = LocalDensity.current.fontScale
    val isLargeFont = fontScale >= 1.12f
    val actionLabelStyle = if (isLargeFont) {
        type.bodySm.copy(fontSize = 11.sp, lineHeight = 14.sp)
    } else {
        type.bodySm
    }
    val actionHorizontalPadding = if (isLargeFont) 6.dp else 10.dp
    val actionIconGap = if (isLargeFont) 3.dp else 5.dp
    val disabledAlpha = if (isActionInFlight) 0.55f else 1f

    val isExpiringSoon = remember(item.discovery.expiresAt) {
        val raw = item.discovery.expiresAt?.trim()?.takeIf { it.isNotEmpty() } ?: return@remember false
        val instant = runCatching { Instant.parse(raw) }.getOrNull() ?: return@remember false
        val diffMs = instant.toEpochMilli() - System.currentTimeMillis()
        diffMs <= 24L * 60L * 60L * 1_000L
    }
    val profileLabel = mix?.localizedMixTitle()
        ?: localizedDiscoveryProfileLabel(item.discovery.profileSlug, item.discovery.mixSlug)
    val subtitleLine = remember(item.discovery.artist, item.discovery.album, item.discovery.title) {
        val album = item.discovery.album?.trim()
            ?.takeIf { it.isNotEmpty() && !it.equals(item.discovery.title.trim(), ignoreCase = true) }
        if (album != null) "${item.discovery.artist} · $album" else item.discovery.artist
    }

    Surface(
        color = colors.surface,
        shape = SoulbeetShapes.lg,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    TrackArtwork(
                        coverArtId = item.track?.coverArtId,
                        artAuthority = artAuthority,
                        fallbackTitle = item.discovery.title,
                        size = 56.dp,
                        shape = SoulbeetShapes.sm,
                    )
                    Surface(
                        onClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onPreview()
                        },
                        color = colors.scrim,
                        shape = CircleShape,
                        modifier = Modifier.size(48.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = if (isPlaying) Icons.Filled.Pause else Icons.Filled.PlayArrow,
                                contentDescription = stringResource(
                                    if (isPlaying) R.string.android_discover_pause_preview_cd else R.string.android_discover_play_preview_cd,
                                ),
                                tint = if (isPlaying) colors.leafGlow else colors.textPrimary,
                                modifier = Modifier.size(22.dp),
                            )
                        }
                    }
                }

                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Surface(
                            color = if (isExpiringSoon) colors.crimsonSurface else colors.leafSurface,
                            shape = SoulbeetShapes.full,
                        ) {
                            Text(
                                text = stringResource(
                                    if (isExpiringSoon) R.string.android_discover_expiring_24h else R.string.android_discover_picked_for_you,
                                ),
                                style = type.monoXs.copy(fontSize = 9.5.sp, lineHeight = 11.sp),
                                color = if (isExpiringSoon) colors.crimsonText else colors.leafText,
                                maxLines = 1,
                                softWrap = false,
                                modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                            )
                        }
                        Surface(
                            color = colors.surfaceLow,
                            shape = SoulbeetShapes.full,
                            border = BorderStroke(1.dp, colors.borderSubtle),
                            modifier = Modifier.weight(1f, fill = false),
                        ) {
                            Text(
                                text = profileLabel.uppercase(),
                                style = type.monoXs.copy(fontSize = 9.5.sp, lineHeight = 11.sp),
                                color = colors.textMuted,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                            )
                        }
                    }

                    Text(
                        text = item.discovery.title,
                        style = type.body.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = subtitleLine,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }

            // Drop / Keep pills + compact 48dp icon-only Skip circle (>= 48dp touch targets)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Surface(
                    onClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        onDrop()
                    },
                    enabled = !isActionInFlight,
                    color = colors.crimsonSurface,
                    shape = SoulbeetShapes.full,
                    border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 48.dp)
                        .alpha(disabledAlpha),
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = actionHorizontalPadding, vertical = 10.dp),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(
                            imageVector = Icons.Filled.Close,
                            contentDescription = null,
                            tint = colors.crimsonText,
                            modifier = Modifier.size(16.dp),
                        )
                        Spacer(Modifier.width(actionIconGap))
                        Text(
                            text = stringResource(R.string.android_curation_drop),
                            style = actionLabelStyle.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.crimsonText,
                            maxLines = 1,
                            softWrap = false,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }

                Button(
                    onClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                        onKeep()
                    },
                    enabled = !isActionInFlight,
                    contentPadding = PaddingValues(horizontal = actionHorizontalPadding, vertical = 10.dp),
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
                    Spacer(Modifier.width(actionIconGap))
                    Text(
                        text = stringResource(R.string.android_curation_keep),
                        style = actionLabelStyle.copy(fontWeight = FontWeight.Bold),
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                }

                Surface(
                    onClick = {
                        haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onSkip()
                    },
                    enabled = !isActionInFlight && canSkip,
                    color = colors.surfaceLow,
                    shape = CircleShape,
                    border = BorderStroke(1.dp, colors.borderDefault),
                    modifier = Modifier
                        .size(48.dp)
                        .alpha(if (!isActionInFlight && canSkip) 1f else 0.45f),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(
                            imageVector = Icons.Filled.SkipNext,
                            contentDescription = stringResource(R.string.android_common_skip),
                            tint = colors.textSecondary,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun RollingMiniSleeveRow(
    mix: ContextualMixUi,
    isActive: Boolean,
    onOpenDetail: () -> Unit,
    onPlayClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val spec = remember(mix.slug) { mixSleeveSpecFor(mix.slug) }
    val normalized = remember(mix.slug) { normalizeMixSlug(mix.slug) }
    val icon = remember(normalized) {
        when (normalized) {
            "conservative", "comfort" -> Icons.Filled.Favorite
            "adventurous", "deep_cuts" -> Icons.Filled.Explore
            else -> Icons.Filled.AutoAwesome
        }
    }
    val title = mix.localizedMixTitle()
    val isPreparingEmpty = mix.isPreparing && mix.trackCount == 0
    val countLabel = if (isPreparingEmpty) {
        mix.localizedPreparationStatusLabel() ?: stringResource(R.string.android_common_preparing)
    } else {
        pluralStringResource(R.plurals.android_plural_tracks, mix.trackCount, mix.trackCount)
    }

    Surface(
        onClick = onOpenDetail,
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(
            width = if (isActive) 1.5.dp else 1.dp,
            color = if (isActive) spec.pillForeground.copy(alpha = 0.72f) else colors.borderSubtle,
        ),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 60.dp),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 12.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Surface(
                color = spec.pillBackground,
                shape = SoulbeetShapes.sm,
                border = BorderStroke(1.dp, spec.borderColor),
                modifier = Modifier.size(38.dp),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = icon,
                        contentDescription = null,
                        tint = spec.pillForeground,
                        modifier = Modifier.size(18.dp),
                    )
                }
            }

            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = title,
                    style = type.body.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = countLabel,
                    style = type.monoXs,
                    color = colors.textMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }

            if (isPreparingEmpty) {
                Box(
                    contentAlignment = Alignment.Center,
                    modifier = Modifier.size(48.dp),
                ) {
                    if (mix.isActivelyPreparing) {
                        CircularProgressIndicator(
                            color = colors.accentText,
                            trackColor = colors.surfaceHighest,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(16.dp),
                        )
                    } else {
                        Icon(
                            imageVector = Icons.Rounded.Schedule,
                            contentDescription = countLabel,
                            tint = colors.textMuted,
                            modifier = Modifier.size(18.dp),
                        )
                    }
                }
            } else {
                Box(
                    modifier = Modifier
                        .size(48.dp)
                        .clip(CircleShape)
                        .clickable(role = Role.Button, onClick = onPlayClick),
                    contentAlignment = Alignment.Center,
                ) {
                    Surface(
                        shape = CircleShape,
                        color = colors.leafSolid,
                        modifier = Modifier.size(38.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.Filled.PlayArrow,
                                contentDescription = stringResource(R.string.android_common_play_item_cd, title),
                                tint = colors.leafInk,
                                modifier = Modifier.size(20.dp),
                            )
                        }
                    }
                }
            }

            Icon(
                imageVector = Icons.AutoMirrored.Filled.KeyboardArrowRight,
                contentDescription = null,
                tint = colors.textMuted,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

@Composable
private fun VaultSleeveCard(
    mix: ContextualMixUi,
    shortSubtitle: String,
    isActive: Boolean,
    onOpenDetail: () -> Unit,
    onPlayClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val spec = remember(mix.slug) { mixSleeveSpecFor(mix.slug) }
    val trackCountText = pluralStringResource(R.plurals.android_plural_tracks, mix.trackCount, mix.trackCount)

    Surface(
        onClick = onOpenDetail,
        shape = RoundedCornerShape(14.dp),
        color = spec.gradientEnd,
        border = BorderStroke(
            width = if (isActive) 1.5.dp else 1.dp,
            color = if (isActive) spec.pillForeground.copy(alpha = 0.78f) else spec.borderColor,
        ),
        modifier = modifier.height(146.dp),
    ) {
        Box(modifier = Modifier.fillMaxSize()) {
            MixSleeveBackdrop(
                slug = mix.slug,
                layout = MixSleeveLayout.SQUARE,
                isActive = isActive,
                modifier = Modifier.matchParentSize(),
            )
            Box(
                modifier = Modifier
                    .matchParentSize()
                    .background(
                        Brush.verticalGradient(
                            colorStops = arrayOf(
                                0.0f to Color(0x1C0B0414),
                                0.50f to Color(0x4A0B0414),
                                1.0f to Color(0xBA0B0414),
                            ),
                        ),
                    ),
            )
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(start = 12.dp, top = 6.dp, end = 6.dp, bottom = 12.dp),
                verticalArrangement = Arrangement.SpaceBetween,
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = trackCountText,
                        style = type.monoXs.copy(fontSize = 10.sp),
                        color = spec.pillForeground,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    Box(
                        modifier = Modifier
                            .size(48.dp)
                            .clip(CircleShape)
                            .clickable(role = Role.Button, onClick = onPlayClick),
                        contentAlignment = Alignment.Center,
                    ) {
                        Surface(
                            shape = CircleShape,
                            color = colors.leafSolid,
                            modifier = Modifier.size(36.dp),
                        ) {
                            Box(contentAlignment = Alignment.Center) {
                                Icon(
                                    imageVector = Icons.Filled.PlayArrow,
                                    contentDescription = stringResource(R.string.android_common_play_item_cd, mix.title),
                                    tint = colors.leafInk,
                                    modifier = Modifier.size(18.dp),
                                )
                            }
                        }
                    }
                }

                Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        text = mix.title,
                        style = type.body.copy(fontWeight = FontWeight.Bold),
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = shortSubtitle,
                        style = type.bodySm.copy(fontSize = 11.5.sp, lineHeight = 15.sp),
                        color = Color(0xCCEBE4F6),
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TimeCapsulesHubCard(
    decades: List<ContextualMixUi>,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val decadeLabels = remember(decades) {
        decades.map { decadeDisplayLabel(it.slug) }
    }
    val decadeCountText = pluralStringResource(
        R.plurals.android_plural_decades_upper,
        decades.size,
        decades.size,
    )
    val summaryLine = decadeLabels.joinToString(" · ")
    val cardContentDesc = stringResource(
        R.string.android_discover_time_capsules_cd,
        decadeCountText,
        summaryLine,
    )

    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = colors.surface,
        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 122.dp)
            .clearAndSetSemantics {
                role = Role.Button
                contentDescription = cardContentDesc
            },
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .background(
                    Brush.linearGradient(
                        colors = listOf(
                            Color(0xFF2B1247),
                            Color(0xFF1F123A),
                            Color(0xFF131D38),
                        ),
                    ),
                ),
        ) {
            // Subtle layered vinyl archive emblem on the trailing edge
            Canvas(modifier = Modifier.matchParentSize()) {
                val centerY = size.height * 0.56f
                val backCenter = Offset(size.width * 0.80f, centerY)
                val frontCenter = Offset(size.width * 0.90f, centerY)
                val baseRadius = size.height * 0.44f

                // Back layered vinyl disc
                drawCircle(
                    color = Color(0x22A855F7),
                    radius = baseRadius * 0.96f,
                    center = backCenter,
                )
                drawCircle(
                    color = Color(0x28D8B4FE),
                    radius = baseRadius * 0.96f,
                    center = backCenter,
                    style = Stroke(width = 1.dp.toPx()),
                )
                drawCircle(
                    color = Color(0x1EE9D5FF),
                    radius = baseRadius * 0.72f,
                    center = backCenter,
                    style = Stroke(width = 0.9.dp.toPx()),
                )

                // Front layered vinyl disc with grooves and warm center label
                drawCircle(
                    color = Color(0x400B0414),
                    radius = baseRadius * 1.04f,
                    center = frontCenter,
                )
                for (factor in listOf(1.04f, 0.86f, 0.68f, 0.52f)) {
                    drawCircle(
                        color = Color(0x29E9D5FF),
                        radius = baseRadius * factor,
                        center = frontCenter,
                        style = Stroke(width = 1.dp.toPx()),
                    )
                }
                drawCircle(
                    color = Color(0x3800FF9D),
                    radius = baseRadius * 0.30f,
                    center = frontCenter,
                )
                drawCircle(
                    color = Color(0x700B0414),
                    radius = baseRadius * 0.10f,
                    center = frontCenter,
                )
            }

            Box(
                modifier = Modifier
                    .matchParentSize()
                    .background(
                        Brush.verticalGradient(
                            colorStops = arrayOf(
                                0.0f to Color(0x1C0B0414),
                                0.55f to Color(0x3D0B0414),
                                1.0f to Color(0xAD0B0414),
                            ),
                        ),
                    ),
            )

            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Surface(
                        color = colors.accentSurface,
                        shape = SoulbeetShapes.full,
                        border = BorderStroke(1.dp, colors.accentText.copy(alpha = 0.35f)),
                    ) {
                        Text(
                            text = decadeCountText,
                            style = type.monoXs.copy(fontSize = 10.sp),
                            color = colors.accentText,
                            maxLines = 1,
                            softWrap = false,
                            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                        )
                    }
                    Surface(
                        color = Color(0x800B0414),
                        shape = CircleShape,
                        border = BorderStroke(1.dp, Color(0x33FFFFFF)),
                        modifier = Modifier.size(34.dp),
                    ) {
                        Box(contentAlignment = Alignment.Center) {
                            Icon(
                                imageVector = Icons.AutoMirrored.Filled.KeyboardArrowRight,
                                contentDescription = null,
                                tint = colors.textPrimary,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }

                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = stringResource(R.string.android_discover_time_capsules),
                        style = type.titleMd.copy(fontWeight = FontWeight.Bold),
                        color = colors.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        decadeLabels.forEach { label ->
                            Surface(
                                color = Color(0x800B0414),
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, Color(0x2EFFFFFF)),
                            ) {
                                Text(
                                    text = label,
                                    style = type.monoXs.copy(fontSize = 10.5.sp, fontWeight = FontWeight.SemiBold),
                                    color = colors.textPrimary,
                                    maxLines = 1,
                                    softWrap = false,
                                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AllMomentsSheet(
    allMoments: List<ContextualMixUi>,
    featuredSlugs: Set<String>,
    preview: InlineMixPreviewUi?,
    state: AppUiState,
    artAuthority: String,
    onSelectMoment: (ContextualMixUi) -> Unit,
    onPlayMix: (ContextualMixUi) -> Unit,
    onPlayTrackAt: (ContextualMixUi, List<FfiTrack>, Int) -> Unit,
    onStarTrack: (FfiTrack) -> Unit,
    onAddToPlaylist: (FfiTrack) -> Unit,
    onShareTrack: (FfiTrack) -> Unit,
    onDismiss: () -> Unit,
    onDismissNotice: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var selectedSlug by remember {
        mutableStateOf(allMoments.firstOrNull()?.slug.orEmpty())
    }
    val selectedMix = remember(allMoments, selectedSlug) {
        allMoments.firstOrNull { it.slug == selectedSlug } ?: allMoments.first()
    }

    LaunchedEffect(selectedMix.slug) {
        onSelectMoment(selectedMix)
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(state.notice, onDismissNotice)
        SheetContent {
            LazyColumn(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp),
                contentPadding = PaddingValues(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                item(key = "moments_sheet_head") {
                    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        Text(
                            text = stringResource(R.string.android_discover_all_moments_count, allMoments.size),
                            style = type.titleMd,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = stringResource(R.string.android_discover_all_moments_sub),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                // 2-column grid of all active moment sleeves
                val pairs = allMoments.chunked(2)
                itemsIndexed(pairs, key = { idx, _ -> "moment_row_$idx" }) { _, rowMixes ->
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        rowMixes.forEach { mix ->
                            val isSelected = mix.slug == selectedMix.slug
                            val isFeatured = normalizeMixSlug(mix.slug) in featuredSlugs
                            val spec = remember(mix.slug) { mixSleeveSpecFor(mix.slug) }
                            val tag = if (isFeatured) {
                                stringResource(R.string.android_discover_active_now_upper)
                            } else {
                                localizedMixSleeveTag(mix)
                            }
                            Surface(
                                onClick = { selectedSlug = mix.slug },
                                shape = RoundedCornerShape(12.dp),
                                color = spec.gradientEnd,
                                border = BorderStroke(
                                    width = if (isSelected) 2.dp else 1.dp,
                                    color = if (isSelected) colors.leafSolid else spec.borderColor,
                                ),
                                modifier = Modifier
                                    .weight(1f)
                                    .height(116.dp),
                            ) {
                                Box(modifier = Modifier.fillMaxSize()) {
                                    MixSleeveBackdrop(
                                        slug = mix.slug,
                                        layout = MixSleeveLayout.WIDE,
                                        isActive = isActiveMixSlug(state.activePlayingMixSlug, mix.slug),
                                        modifier = Modifier.matchParentSize(),
                                    )
                                    Box(
                                        modifier = Modifier
                                            .matchParentSize()
                                            .background(
                                                Brush.verticalGradient(
                                                    colorStops = arrayOf(
                                                        0.0f to Color(0x300B0414),
                                                        0.55f to Color(0x660B0414),
                                                        1.0f to Color(0xC20B0414),
                                                    ),
                                                ),
                                            ),
                                    )
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .padding(start = 10.dp, top = 3.dp, end = 3.dp, bottom = 10.dp),
                                        verticalArrangement = Arrangement.SpaceBetween,
                                    ) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.SpaceBetween,
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            Surface(
                                                color = if (isFeatured) colors.leafSurface else spec.pillBackground,
                                                shape = SoulbeetShapes.full,
                                                modifier = Modifier.weight(1f, fill = false),
                                            ) {
                                                Text(
                                                    text = tag,
                                                    style = type.monoXs.copy(fontSize = 9.sp, lineHeight = 11.sp),
                                                    color = if (isFeatured) colors.leafText else spec.pillForeground,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                                                )
                                            }
                                            Spacer(Modifier.width(4.dp))
                                            Box(
                                                modifier = Modifier
                                                    .size(48.dp)
                                                    .clip(CircleShape)
                                                    .clickable(role = Role.Button, onClick = { onPlayMix(mix) }),
                                                contentAlignment = Alignment.Center,
                                            ) {
                                                Surface(
                                                    shape = CircleShape,
                                                    color = colors.leafSolid,
                                                    modifier = Modifier.size(34.dp),
                                                ) {
                                                    Box(contentAlignment = Alignment.Center) {
                                                        Icon(
                                                            imageVector = Icons.Filled.PlayArrow,
                                                            contentDescription = stringResource(R.string.android_common_play_item_cd, mix.title),
                                                            tint = colors.leafInk,
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                }
                                            }
                                        }

                                        Column(verticalArrangement = Arrangement.spacedBy(1.dp)) {
                                            Text(
                                                text = mix.title,
                                                style = type.body.copy(fontWeight = FontWeight.Bold),
                                                color = colors.textPrimary,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            Text(
                                                text = pluralStringResource(R.plurals.android_plural_tracks, mix.trackCount, mix.trackCount),
                                                style = type.monoXs.copy(fontSize = 10.sp),
                                                color = Color(0xCCEBE4F6),
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                        }
                                    }
                                }
                            }
                        }
                        if (rowMixes.size == 1) {
                            Spacer(modifier = Modifier.weight(1f))
                        }
                    }
                }

                // Track preview panel right below inside the same sheet
                item(key = "moments_preview_header") {
                    val selectedTrackCountText = pluralStringResource(
                        R.plurals.android_plural_tracks,
                        selectedMix.trackCount,
                        selectedMix.trackCount,
                    )
                    SheetPreviewPanelHeader(
                        title = selectedMix.title,
                        subtitle = "${selectedMix.subtitle} · $selectedTrackCountText",
                        playLabel = stringResource(R.string.android_common_play),
                        onPlay = {
                            val loadedTracks = preview?.takeIf { it.slug == selectedMix.slug }?.tracks.orEmpty()
                            if (loadedTracks.isNotEmpty()) {
                                onPlayTrackAt(selectedMix, loadedTracks, 0)
                            } else {
                                onPlayMix(selectedMix)
                            }
                        },
                    )
                }

                val activePreview = preview?.takeIf { it.slug == selectedMix.slug }
                when {
                    activePreview == null || activePreview.isLoading -> {
                        item(key = "moments_preview_loading") {
                            PreviewTracksLoadingRow()
                        }
                    }
                    activePreview.error != null -> {
                        item(key = "moments_preview_error") {
                            PreviewTracksErrorCard(
                                message = activePreview.error,
                                onRetry = { onSelectMoment(selectedMix) },
                            )
                        }
                    }
                    activePreview.tracks.isEmpty() -> {
                        item(key = "moments_preview_empty") {
                            Text(
                                text = stringResource(R.string.android_discover_no_tracks_mix),
                                style = type.bodySm,
                                color = colors.textMuted,
                                modifier = Modifier.padding(vertical = 12.dp),
                            )
                        }
                    }
                    else -> {
                        itemsIndexed(
                            activePreview.tracks,
                            key = { idx, tr -> "mp_${selectedMix.slug}_${idx}_${tr.id}" },
                        ) { idx, track ->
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
                                onClick = { onPlayTrackAt(selectedMix, activePreview.tracks, idx) },
                                onStarClick = { onStarTrack(track) },
                                onAddToPlaylistClick = { onAddToPlaylist(track) },
                                onShareClick = if (!track.isDiscovery) ({ onShareTrack(track) }) else null,
                            )
                        }
                    }
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun TimeCapsulesSheet(
    decades: List<ContextualMixUi>,
    preview: InlineMixPreviewUi?,
    state: AppUiState,
    artAuthority: String,
    onSelectDecade: (ContextualMixUi) -> Unit,
    onPlayMix: (ContextualMixUi) -> Unit,
    onPlayTrackAt: (ContextualMixUi, List<FfiTrack>, Int) -> Unit,
    onStarTrack: (FfiTrack) -> Unit,
    onAddToPlaylist: (FfiTrack) -> Unit,
    onShareTrack: (FfiTrack) -> Unit,
    onDismiss: () -> Unit,
    onDismissNotice: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    var selectedSlug by remember {
        mutableStateOf(decades.firstOrNull()?.slug.orEmpty())
    }
    val selectedDecade = remember(decades, selectedSlug) {
        decades.firstOrNull { it.slug == selectedSlug } ?: decades.first()
    }

    LaunchedEffect(selectedDecade.slug) {
        onSelectDecade(selectedDecade)
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = sheetState,
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(state.notice, onDismissNotice)
        SheetContent {
            LazyColumn(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp),
                contentPadding = PaddingValues(bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                item(key = "capsules_sheet_head") {
                    Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
                        Text(
                            text = stringResource(R.string.android_discover_time_capsules),
                            style = type.titleMd,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = stringResource(R.string.android_discover_time_capsules_sub),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                }

                // Decade sleeves row
                item(key = "capsules_decade_row") {
                    LazyRow(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        items(decades, key = { it.slug }) { mix ->
                            val isSelected = mix.slug == selectedDecade.slug
                            val spec = remember(mix.slug) { mixSleeveSpecFor(mix.slug) }
                            val eraLabel = remember(mix.slug) { decadeDisplayLabel(mix.slug) }
                            Surface(
                                onClick = { selectedSlug = mix.slug },
                                shape = RoundedCornerShape(14.dp),
                                color = spec.gradientEnd,
                                border = BorderStroke(
                                    width = if (isSelected) 2.dp else 1.dp,
                                    color = if (isSelected) colors.leafSolid else spec.borderColor,
                                ),
                                modifier = Modifier
                                    .width(168.dp)
                                    .height(132.dp),
                            ) {
                                Box(modifier = Modifier.fillMaxSize()) {
                                    MixSleeveBackdrop(
                                        slug = mix.slug,
                                        layout = MixSleeveLayout.SQUARE,
                                        isActive = isActiveMixSlug(state.activePlayingMixSlug, mix.slug),
                                        modifier = Modifier.matchParentSize(),
                                    )
                                    Box(
                                        modifier = Modifier
                                            .matchParentSize()
                                            .background(
                                                Brush.verticalGradient(
                                                    colorStops = arrayOf(
                                                        0.0f to Color(0x260B0414),
                                                        0.55f to Color(0x520B0414),
                                                        1.0f to Color(0xBF0B0414),
                                                    ),
                                                ),
                                            ),
                                    )
                                    Column(
                                        modifier = Modifier
                                            .fillMaxSize()
                                            .padding(start = 12.dp, top = 5.dp, end = 5.dp, bottom = 12.dp),
                                        verticalArrangement = Arrangement.SpaceBetween,
                                    ) {
                                        Row(
                                            modifier = Modifier.fillMaxWidth(),
                                            horizontalArrangement = Arrangement.SpaceBetween,
                                            verticalAlignment = Alignment.CenterVertically,
                                        ) {
                                            Surface(
                                                color = if (isSelected) colors.leafSurface else spec.pillBackground,
                                                shape = SoulbeetShapes.full,
                                                modifier = Modifier.weight(1f, fill = false),
                                            ) {
                                                Text(
                                                    text = pluralStringResource(R.plurals.android_plural_tracks, mix.trackCount, mix.trackCount),
                                                    style = type.monoXs.copy(fontSize = 9.5.sp),
                                                    color = if (isSelected) colors.leafText else spec.pillForeground,
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                    modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                                                )
                                            }
                                            Spacer(Modifier.width(6.dp))
                                            Box(
                                                modifier = Modifier
                                                    .size(48.dp)
                                                    .clip(CircleShape)
                                                    .clickable(role = Role.Button, onClick = { onPlayMix(mix) }),
                                                contentAlignment = Alignment.Center,
                                            ) {
                                                Surface(
                                                    shape = CircleShape,
                                                    color = colors.leafSolid,
                                                    modifier = Modifier.size(34.dp),
                                                ) {
                                                    Box(contentAlignment = Alignment.Center) {
                                                        Icon(
                                                            imageVector = Icons.Filled.PlayArrow,
                                                            contentDescription = stringResource(R.string.android_discover_play_era_capsule_cd, eraLabel),
                                                            tint = colors.leafInk,
                                                            modifier = Modifier.size(18.dp),
                                                        )
                                                    }
                                                }
                                            }
                                        }

                                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                            Text(
                                                text = eraLabel,
                                                style = type.titleLg,
                                                color = colors.textPrimary,
                                                maxLines = 1,
                                                overflow = TextOverflow.Ellipsis,
                                            )
                                            Text(
                                                text = mix.title,
                                                style = type.bodySm.copy(fontSize = 11.5.sp),
                                                color = Color(0xCCEBE4F6),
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

                // Track preview panel right below inside the same sheet
                val selectedEraLabel = decadeDisplayLabel(selectedDecade.slug)
                item(key = "capsules_preview_header") {
                    SheetPreviewPanelHeader(
                        title = stringResource(R.string.android_discover_era_capsule_title, selectedEraLabel),
                        subtitle = pluralStringResource(
                            R.plurals.android_plural_library_tracks,
                            selectedDecade.trackCount,
                            selectedDecade.trackCount,
                        ),
                        playLabel = stringResource(R.string.android_discover_play_era, selectedEraLabel),
                        onPlay = {
                            val loadedTracks = preview?.takeIf { it.slug == selectedDecade.slug }?.tracks.orEmpty()
                            if (loadedTracks.isNotEmpty()) {
                                onPlayTrackAt(selectedDecade, loadedTracks, 0)
                            } else {
                                onPlayMix(selectedDecade)
                            }
                        },
                    )
                }

                val activePreview = preview?.takeIf { it.slug == selectedDecade.slug }
                when {
                    activePreview == null || activePreview.isLoading -> {
                        item(key = "capsules_preview_loading") {
                            PreviewTracksLoadingRow()
                        }
                    }
                    activePreview.error != null -> {
                        item(key = "capsules_preview_error") {
                            PreviewTracksErrorCard(
                                message = activePreview.error,
                                onRetry = { onSelectDecade(selectedDecade) },
                            )
                        }
                    }
                    activePreview.tracks.isEmpty() -> {
                        item(key = "capsules_preview_empty") {
                            Text(
                                text = stringResource(R.string.android_discover_no_tracks_era),
                                style = type.bodySm,
                                color = colors.textMuted,
                                modifier = Modifier.padding(vertical = 12.dp),
                            )
                        }
                    }
                    else -> {
                        itemsIndexed(
                            activePreview.tracks,
                            key = { idx, tr -> "cp_${selectedDecade.slug}_${idx}_${tr.id}" },
                        ) { idx, track ->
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
                                onClick = { onPlayTrackAt(selectedDecade, activePreview.tracks, idx) },
                                onStarClick = { onStarTrack(track) },
                                onAddToPlaylistClick = { onAddToPlaylist(track) },
                                onShareClick = if (!track.isDiscovery) ({ onShareTrack(track) }) else null,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SheetPreviewPanelHeader(
    title: String,
    subtitle: String,
    playLabel: String,
    onPlay: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        HorizontalDivider(color = colors.borderSubtle)
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = title,
                    style = type.body.copy(fontWeight = FontWeight.Bold),
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = subtitle,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Button(
                onClick = onPlay,
                colors = ButtonDefaults.buttonColors(
                    containerColor = colors.leafSolid,
                    contentColor = colors.leafInk,
                ),
                shape = SoulbeetShapes.full,
                contentPadding = PaddingValues(horizontal = 14.dp, vertical = 10.dp),
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Icon(
                    imageVector = Icons.Filled.PlayArrow,
                    contentDescription = null,
                    modifier = Modifier.size(16.dp),
                )
                Spacer(Modifier.width(4.dp))
                Text(
                    text = playLabel,
                    style = type.bodySm.copy(fontWeight = FontWeight.Bold),
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}

@Composable
private fun PreviewTracksLoadingRow() {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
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
            modifier = Modifier.size(18.dp),
        )
        Spacer(Modifier.width(10.dp))
        Text(
            text = stringResource(R.string.android_common_loading_tracks),
            style = type.bodySm,
            color = colors.textSecondary,
        )
    }
}

@Composable
private fun PreviewTracksErrorCard(
    message: String,
    onRetry: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Surface(
        color = colors.crimsonSurface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.35f)),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = message,
                style = type.bodySm,
                color = colors.crimsonText,
            )
            OutlinedButton(
                onClick = onRetry,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.crimsonText.copy(alpha = 0.45f)),
                colors = ButtonDefaults.outlinedButtonColors(contentColor = colors.textPrimary),
                modifier = Modifier.heightIn(min = 48.dp),
            ) {
                Text(
                    text = stringResource(R.string.android_common_try_again),
                    style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TasteAndWeatherDialog(
    profile: UserCultureProfileUi?,
    hasLoadedCultureProfile: Boolean,
    isOfflineOnly: Boolean,
    liveWeatherLocationEnabled: Boolean,
    onToggleLiveWeatherLocation: (Boolean) -> Unit,
    onRetry: () -> Unit,
    onDismiss: () -> Unit,
    onSave: (homeCountry: String?, ratio: Float, weatherCity: String?) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current

    if (profile == null) {
        AlertDialog(
            onDismissRequest = onDismiss,
            containerColor = colors.surfaceHigh,
            title = {
                Text(text = stringResource(R.string.android_discover_taste_weather), style = type.titleMd, color = colors.textPrimary)
            },
            text = {
                Column(
                    modifier = Modifier.verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    when {
                        !hasLoadedCultureProfile -> {
                            Row(
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                CircularProgressIndicator(
                                    color = colors.leafSolid,
                                    strokeWidth = 2.dp,
                                    modifier = Modifier.size(18.dp),
                                )
                                Text(
                                    text = stringResource(R.string.android_discover_taste_loading),
                                    style = type.bodySm,
                                    color = colors.textSecondary,
                                )
                            }
                        }
                        isOfflineOnly -> {
                            Text(
                                text = stringResource(R.string.android_discover_taste_offline),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                        }
                        else -> {
                            Text(
                                text = stringResource(R.string.android_discover_taste_error),
                                style = type.bodySm,
                                color = colors.textSecondary,
                            )
                            OutlinedButton(
                                onClick = onRetry,
                                shape = SoulbeetShapes.full,
                                border = BorderStroke(1.dp, colors.leafText.copy(alpha = 0.45f)),
                                modifier = Modifier.heightIn(min = 48.dp),
                            ) {
                                Text(stringResource(R.string.android_common_retry), style = type.bodySm, color = colors.leafText)
                            }
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = onDismiss) {
                    Text(stringResource(R.string.android_common_close), color = colors.textSecondary)
                }
            },
        )
        return
    }

    var country by rememberSaveable(profile.homeCountry) { mutableStateOf(profile.homeCountry ?: "") }
    var weatherCity by rememberSaveable(profile.weatherCity) { mutableStateOf(profile.weatherCity ?: "") }
    var ratio by rememberSaveable(profile.localCultureRatio) {
        mutableFloatStateOf(profile.localCultureRatio)
    }
    val weights = profile.inferredAreaWeights
    val localShort = stringResource(R.string.android_discover_local_short)
    val intlShort = stringResource(R.string.android_discover_intl_short)
    val originsSummary = if (weights.isNotEmpty()) {
        FormattingUtils.formatTasteDnaSummary(weights)
    } else {
        val pct = (ratio * 100f).roundToInt()
        val code = country.trim().ifEmpty { profile.homeCountry ?: localShort }
        stringResource(R.string.android_discover_taste_split, code, pct.toString(), intlShort, (100 - pct).toString())
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        properties = TextFieldDialogProperties,
        modifier = Modifier.textFieldDialogWidth(),
        containerColor = colors.surfaceHigh,
        title = {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(text = stringResource(R.string.android_discover_taste_weather), style = type.titleMd, color = colors.textPrimary)
                Text(
                    text = stringResource(R.string.android_discover_taste_subtitle),
                    style = type.bodySm,
                    color = colors.textSecondary,
                )
            }
        },
        text = {
            Column(
                modifier = Modifier.verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                // Music Origins bar (moved here from removed Discover feed card)
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        text = stringResource(R.string.android_discover_music_origins),
                        style = type.body.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.textPrimary,
                    )
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(8.dp)
                            .clip(SoulbeetShapes.full)
                            .background(colors.surfaceLow),
                        horizontalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        val barSegments = if (weights.isNotEmpty()) {
                            weights.take(4)
                        } else {
                            val clamped = ratio.coerceIn(0.05f, 0.95f)
                            listOf("LOCAL" to clamped, "INTL" to (1f - clamped))
                        }
                        val palette = listOf(colors.leafSolid, colors.accentText, colors.gold, colors.borderStrong)
                        barSegments.forEachIndexed { idx, (_, weight) ->
                            Box(
                                modifier = Modifier
                                    .weight(weight.coerceAtLeast(0.05f))
                                    .height(8.dp)
                                    .background(palette[idx % palette.size]),
                            )
                        }
                    }
                    Text(
                        text = originsSummary,
                        style = type.monoXs,
                        color = colors.textSecondary,
                    )
                    if (profile.preferredLanguages.isNotEmpty() || profile.inferredLocalTags.isNotEmpty()) {
                        FlowRow(
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            profile.preferredLanguages.take(3).forEach { lang ->
                                Surface(
                                    color = colors.leafSurface,
                                    shape = SoulbeetShapes.full,
                                ) {
                                    Text(
                                        text = lang.uppercase(),
                                        style = type.monoXs.copy(fontSize = 10.sp),
                                        color = colors.leafText,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                    )
                                }
                            }
                            profile.inferredLocalTags.take(5).forEach { tag ->
                                Surface(
                                    color = colors.surface,
                                    shape = SoulbeetShapes.full,
                                    border = BorderStroke(1.dp, colors.borderSubtle),
                                ) {
                                    Text(
                                        text = tag,
                                        style = type.monoXs.copy(fontSize = 10.sp),
                                        color = colors.textSecondary,
                                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
                                    )
                                }
                            }
                        }
                    }
                }

                HorizontalDivider(color = colors.borderSubtle)

                OutlinedTextField(
                    value = country,
                    onValueChange = { country = it.take(2).uppercase(Locale.ROOT) },
                    label = { Text(stringResource(R.string.android_discover_home_country_label)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = weatherCity,
                    onValueChange = { weatherCity = it.take(100) },
                    label = { Text(stringResource(R.string.android_discover_weather_city_label)) },
                    placeholder = { Text(stringResource(R.string.android_discover_weather_city_placeholder)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 52.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(
                        modifier = Modifier
                            .weight(1f)
                            .padding(end = 12.dp),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.android_discover_live_location),
                            style = type.body,
                            color = colors.textPrimary,
                        )
                        Text(
                            text = stringResource(R.string.android_discover_live_location_sub),
                            style = type.bodySm,
                            color = colors.textSecondary,
                        )
                    }
                    Switch(
                        checked = liveWeatherLocationEnabled,
                        onCheckedChange = onToggleLiveWeatherLocation,
                        colors = SwitchDefaults.colors(
                            checkedThumbColor = colors.leafInk,
                            checkedTrackColor = colors.leafSolid,
                            uncheckedThumbColor = colors.textMuted,
                            uncheckedTrackColor = colors.surface,
                        ),
                    )
                }
                Column {
                    val pct = (ratio * 100f).roundToInt()
                    Text(
                        text = stringResource(R.string.android_discover_local_balance, pct.toString(), (100 - pct).toString()),
                        style = type.monoSm,
                        color = colors.leafText,
                    )
                    Slider(
                        value = ratio,
                        onValueChange = { ratio = it },
                        colors = SliderDefaults.colors(
                            thumbColor = colors.leafSolid,
                            activeTrackColor = colors.leafSolid,
                            inactiveTrackColor = colors.surfaceLow,
                        ),
                    )
                }
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    val trimmedCity = weatherCity.trim()
                    val existingCity = profile.weatherCity?.trim().orEmpty()
                    onSave(
                        country.takeIf { it.isNotBlank() },
                        ratio,
                        if (trimmedCity.equals(existingCity, ignoreCase = true)) null else trimmedCity,
                    )
                },
            ) {
                Text(stringResource(R.string.android_common_save), color = colors.leafText)
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.android_common_cancel), color = colors.textSecondary)
            }
        },
    )
}
