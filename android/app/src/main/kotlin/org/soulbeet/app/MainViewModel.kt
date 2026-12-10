package org.soulbeet.app

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.work.Constraints
import androidx.work.Data
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.data.AcquireAndPlayOutcome
import org.soulbeet.app.data.AcquireWsEvent
import org.soulbeet.app.data.AlbumCurationResultUi
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.CoarseLocationProvider
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.DiscoveryCacheStore
import org.soulbeet.app.data.DiscoveryProgressUi
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.app.data.PendingDropUndoController
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ShareController
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.TrackLyricsData
import org.soulbeet.app.data.UserCultureProfileUi
import org.soulbeet.app.data.parseAudioQualityProfile
import org.soulbeet.app.data.sameDisplayMixes
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.normalizeMixSlug
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDomainRevisions
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxSummary
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiRemoteAlbumDetail
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.core.FfiShareHistoryEntry
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiShareTracksResponse
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.MAX_ENDLESS_BATCH_SIZE
import org.soulbeet.media.MAX_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.MIN_ENDLESS_BATCH_SIZE
import org.soulbeet.media.MIN_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.ReplayGainCalculator
import org.soulbeet.media.ReplayGainMode
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.OfflineSyncWorker
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SoulbeetWorkScheduler
import org.soulbeet.media.endlessFeelToKey
import org.soulbeet.media.normalizeEndlessFeelKey
import org.soulbeet.media.parseEndlessFeel
import java.io.File
import java.time.LocalTime
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.abs

enum class AppTab(val label: String) {
    HOME("Home"),
    DISCOVER("Discover"),
    SEARCH("Search"),
    LIBRARY("Library"),
}

enum class SearchFilter(val label: String) {
    ALL("All"),
    TRACKS("Tracks"),
    ALBUMS("Albums"),
    ARTISTS("Artists"),
}

enum class LibraryCategory(val label: String) {
    PLAYLISTS("Playlists"),
    TRACKS("Tracks"),
    ARTISTS("Artists"),
    ALBUMS("Albums"),
    STARRED("Starred"),
    DISCOVERY("Discovery"),
    OFFLINE("Cached"),
}

data class QuickResumeItem(
    val id: String,
    val title: String,
    val subtitle: String,
    val coverArtId: String?,
    val isOfflineReady: Boolean,
    val containerMediaId: String,
    val isPlaylist: Boolean = false,
    val playlistSlug: String? = null,
    val playlistKind: String? = null,
)

data class TriageCardItem(
    val discovery: FfiDiscoveryTrack,
    val track: FfiTrack?,
    val isOfflineCached: Boolean,
)

enum class ContainerKind {
    USER_PLAYLIST,
    SMART_PLAYLIST,
    ALBUM,
    ARTIST,
}

data class UiNotice(
    val message: String,
    val isError: Boolean = false,
)

data class PinDownloadProgress(
    val completed: Int = 0,
    val total: Int = 0,
) {
    /**
     * Determinate progress fraction in `[0.08f, 1f]` when [total] > 0, or `null` when
     * resolving missing tracks (indeterminate spinner).
     */
    val fraction: Float?
        get() = if (total > 0) (completed.toFloat() / total.toFloat()).coerceIn(0.08f, 1f) else null
}

/**
 * Returns `true` only when [playlist] is a static user-created playlist owned by [username]
 * (or when owner/username is blank so legacy unattributed records remain editable).
 */
internal fun isOwnedStaticUserPlaylist(playlist: FfiPlaylist, username: String): Boolean {
    if (playlist.kind != "user" || playlist.isSmart) return false
    val owner = playlist.owner?.trim().orEmpty()
    val currentUser = username.trim()
    return owner.isEmpty() || currentUser.isEmpty() || owner.equals(currentUser, ignoreCase = true)
}

data class ContainerDetailUi(
    val id: String,
    val kind: ContainerKind,
    val title: String,
    val subtitle: String,
    val comment: String? = null,
    val coverArtId: String?,
    val pinTarget: FfiPinTarget?,
    val isPinned: Boolean,
    val tracks: List<FfiTrack>,
    val slug: String? = null,
    val playlistKind: String? = null,
    val isLoading: Boolean = false,
) {
    val isStaticUserPlaylist: Boolean get() = kind == ContainerKind.USER_PLAYLIST
    val isSmartOrSystemPlaylist: Boolean get() = kind == ContainerKind.SMART_PLAYLIST
}

data class MixDetailUi(
    val mix: ContextualMixUi,
    val tracks: List<FfiTrack> = emptyList(),
    val isLoading: Boolean = true,
    val error: String? = null,
)

data class InlineMixPreviewUi(
    val slug: String,
    val tracks: List<FfiTrack> = emptyList(),
    val isLoading: Boolean = true,
    val error: String? = null,
)

data class RemoteAlbumDetailUi(
    val album: FfiOnlineAlbumMatch,
    val tracks: List<FfiOnlineTrackMatch> = emptyList(),
    val isLoading: Boolean = true,
    val error: String? = null,
    val isDownloading: Boolean = false,
    val downloadMessage: String? = null,
    val downloadIsError: Boolean = false,
    val returnToArtist: FfiOnlineArtistMatch? = null,
)

data class RemoteArtistDetailUi(
    val artist: FfiOnlineArtistMatch,
    val detail: FfiRemoteArtistDetail? = null,
    val isLoading: Boolean = true,
    val error: String? = null,
)

sealed interface ShareTarget {
    data class Track(
        val songId: String,
        val title: String,
        val artist: String,
        val album: String?,
    ) : ShareTarget

    data class Album(
        val albumId: String,
        val title: String,
        val artist: String?,
        val trackCount: Int,
    ) : ShareTarget
}

data class ShareSheetUiState(
    val target: ShareTarget,
    val recipients: List<FfiShareRecipient> = emptyList(),
    val selectedRecipientIds: Set<String> = emptySet(),
    val isLoadingRecipients: Boolean = true,
    val recipientsError: String? = null,
    val shareableTrackCount: Int? = null,
    val unshareableTrackCount: Int = 0,
    val blockedReason: String? = null,
    val blockedMessage: String? = null,
    val isSubmitting: Boolean = false,
    val submitError: String? = null,
    val result: FfiShareTracksResponse? = null,
)

data class ShareHistoryUiState(
    val isOpen: Boolean = false,
    val direction: FfiShareDirection = FfiShareDirection.ALL,
    val entries: List<FfiShareHistoryEntry> = emptyList(),
    val isLoading: Boolean = false,
    val error: String? = null,
)

data class MatchPickerUiState(
    val groupId: String,
    val itemKey: String,
    val loading: Boolean = false,
    val choices: FfiMatchChoices? = null,
    val error: String? = null,
    val submitting: Boolean = false,
)

/**
 * Tracks the authoritative origin of the currently loaded playback queue so sleeve animations
 * never false-positive when an Album, Artist, or Track shares a name with a Mix (e.g. "Rainy Day",
 * "Morning", "Focus"), while still supporting external playback (e.g. Android Auto).
 */
sealed interface PlaybackOrigin {
    data class Mix(val slug: String, val playlistId: String? = null) : PlaybackOrigin
    data class Playlist(val playlistId: String, val sleeveSlug: String? = null) : PlaybackOrigin
    data object NonMix : PlaybackOrigin
    data object UnknownExternal : PlaybackOrigin
}

internal data class PendingOriginDispatch(
    val origin: PlaybackOrigin,
    val expectedSourceLabel: String? = null,
    val expectedQueueIds: List<String>? = null,
    val commitOnTransitionOnly: Boolean = false,
)

internal fun reconcilePlaybackOrigin(
    currentOrigin: PlaybackOrigin,
    pendingDispatch: PendingOriginDispatch?,
    prevPlayback: MediaPlaybackUiState,
    newPlayback: MediaPlaybackUiState,
): Pair<PlaybackOrigin, PendingOriginDispatch?> {
    if (newPlayback.currentTrackId.isNullOrBlank()) {
        return PlaybackOrigin.NonMix to null
    }
    val trackChanged = newPlayback.currentTrackId != prevPlayback.currentTrackId
    val queueChanged = newPlayback.queueTrackIds != prevPlayback.queueTrackIds
    val sourceLabelChanged = newPlayback.sourceLabel != prevPlayback.sourceLabel

    if (pendingDispatch != null && (queueChanged || trackChanged || sourceLabelChanged)) {
        val labelMatches = !pendingDispatch.expectedSourceLabel.isNullOrBlank() &&
            newPlayback.sourceLabel.equals(pendingDispatch.expectedSourceLabel, ignoreCase = true)
        val queueMatches = pendingDispatch.expectedQueueIds != null &&
            newPlayback.queueTrackIds == pendingDispatch.expectedQueueIds
        val matchesPending = when {
            pendingDispatch.expectedQueueIds != null -> queueMatches || labelMatches
            !pendingDispatch.expectedSourceLabel.isNullOrBlank() -> labelMatches
            else -> queueChanged || trackChanged
        }
        if (matchesPending) {
            return pendingDispatch.origin to null
        }
        // Unrelated external queue change arrived while a pending dispatch was waiting.
        if (queueChanged || sourceLabelChanged) {
            return PlaybackOrigin.UnknownExternal to null
        }
        return currentOrigin to pendingDispatch
    }

    // External queue or sourceLabel replacement (including sourceLabel becoming null) clears explicit origin.
    if (queueChanged || sourceLabelChanged) {
        return PlaybackOrigin.UnknownExternal to null
    }

    return currentOrigin to pendingDispatch
}

internal fun resolveActivePlayingMixSlug(
    isPlaying: Boolean,
    currentTrackId: String?,
    playbackOrigin: PlaybackOrigin,
    sourceLabel: String?,
    contextualMixes: List<ContextualMixUi>,
    playlists: List<FfiPlaylist>,
): String? {
    if (!isPlaying || currentTrackId.isNullOrBlank()) return null

    return when (playbackOrigin) {
        is PlaybackOrigin.Mix -> normalizeMixSlug(playbackOrigin.slug)
        is PlaybackOrigin.Playlist -> {
            playbackOrigin.sleeveSlug?.trim()?.takeIf { it.isNotEmpty() }?.let(::normalizeMixSlug)
                ?: contextualMixes.firstOrNull { it.navidromePlaylistId == playbackOrigin.playlistId }
                    ?.let { normalizeMixSlug(it.slug) }
                ?: playlists.firstOrNull { it.id == playbackOrigin.playlistId }
                    ?.let { pl -> resolvePlaylistSleeveSlug(name = pl.name, slug = pl.slug, kind = pl.kind) }
        }
        PlaybackOrigin.NonMix -> null
        PlaybackOrigin.UnknownExternal -> {
            val label = sourceLabel?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            contextualMixes.firstOrNull { mix ->
                mix.title.equals(label, ignoreCase = true) ||
                    normalizeMixSlug(mix.slug) == normalizeMixSlug(label)
            }?.let { return normalizeMixSlug(it.slug) }

            playlists.firstOrNull { pl ->
                pl.name.equals(label, ignoreCase = true)
            }?.let { pl ->
                return resolvePlaylistSleeveSlug(name = pl.name, slug = pl.slug, kind = pl.kind)
            }

            resolvePlaylistSleeveSlug(name = label)
        }
    }
}

internal fun resolveActivePlayingPlaylistId(
    isPlaying: Boolean,
    currentTrackId: String?,
    playbackOrigin: PlaybackOrigin,
    sourceLabel: String?,
    contextualMixes: List<ContextualMixUi>,
    playlists: List<FfiPlaylist>,
): String? {
    if (!isPlaying || currentTrackId.isNullOrBlank()) return null

    return when (playbackOrigin) {
        is PlaybackOrigin.Playlist -> playbackOrigin.playlistId.trim().takeIf { it.isNotEmpty() }
        is PlaybackOrigin.Mix -> {
            playbackOrigin.playlistId?.trim()?.takeIf { it.isNotEmpty() }
                ?: contextualMixes.firstOrNull { isActiveMixSlug(playbackOrigin.slug, it.slug) }
                    ?.navidromePlaylistId
                    ?.takeIf { it.isNotBlank() }
                ?: playlists.firstOrNull { pl ->
                    val plSlug = resolvePlaylistSleeveSlug(name = pl.name, slug = pl.slug, kind = pl.kind)
                    isActiveMixSlug(playbackOrigin.slug, plSlug)
                }?.id
        }
        PlaybackOrigin.NonMix -> null
        PlaybackOrigin.UnknownExternal -> {
            val label = sourceLabel?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            playlists.firstOrNull { it.name.equals(label, ignoreCase = true) }?.id
        }
    }
}

data class QueueTrack(
    val index: Int,
    val track: FfiTrack,
    val displayIndex: Int = index,
    val isEndless: Boolean = false,
    val reasonLabel: String? = null,
)

data class AppUiState(
    val isBooting: Boolean = true,
    val hasLoadedLibrarySnapshot: Boolean = false,
    val hasLoadedDiscoveryMeta: Boolean = false,
    val hasLoadedCultureProfile: Boolean = false,
    val isCompletingInitialSync: Boolean = false,
    val config: PersistedAppConfig = PersistedAppConfig(),
    val liveWeatherLocationEnabled: Boolean = false,
    val isConnecting: Boolean = false,
    val connectError: String? = null,
    val selectedTab: AppTab = AppTab.HOME,
    val playback: MediaPlaybackUiState = MediaPlaybackUiState(),
    val playbackOrigin: PlaybackOrigin = PlaybackOrigin.UnknownExternal,
    val shuffleEnabled: Boolean = false,
    val repeatMode: Int = 0,
    val currentTrackDetails: FfiTrack? = null,
    val currentDiscoveryInfo: FfiDiscoveryTrack? = null,
    val queueTracks: List<FfiTrack> = emptyList(),
    val isLoadingQueue: Boolean = false,
    // Home & Discover
    val quickResume: List<QuickResumeItem> = emptyList(),
    val contextualMixes: List<ContextualMixUi> = emptyList(),
    val lastDiscoveryUpdatedMs: Long? = null,
    val isRefreshingDiscovery: Boolean = false,
    val cultureProfile: UserCultureProfileUi? = null,
    val steeringInFlight: Boolean = false,
    val triageDeck: List<TriageCardItem> = emptyList(),
    val inFlightTriageIds: Set<String> = emptySet(),
    val recentTracks: List<FfiTrack> = emptyList(),
    // Search
    val searchQuery: String = "",
    val searchFilter: SearchFilter = SearchFilter.ALL,
    val searchResults: FfiSearchResults? = null,
    val isSearching: Boolean = false,
    val isSearchingRemote: Boolean = false,
    val remoteSearchError: String? = null,
    val acquiringStages: Map<String, String> = emptyMap(),
    // Library
    val libraryCategory: LibraryCategory = LibraryCategory.PLAYLISTS,
    val playlists: List<FfiPlaylist> = emptyList(),
    val artists: List<FfiArtist> = emptyList(),
    val albums: List<FfiAlbum> = emptyList(),
    val libraryTracks: List<FfiTrack> = emptyList(),
    val libraryTracksTotal: Long = 0L,
    val libraryTracksNextOffset: Int = 0,
    val libraryTracksHasMore: Boolean = false,
    val libraryTracksLoading: Boolean = false,
    val libraryTracksError: String? = null,
    val libraryTrackSort: FfiTrackSort = FfiTrackSort.TITLE,
    val libraryTrackSortAsc: Boolean = true,
    val libraryTrackQuery: String = "",
    val starredTracks: List<FfiTrack> = emptyList(),
    val discoveryTracks: List<FfiDiscoveryTrack> = emptyList(),
    val offlineTrackIds: Set<String> = emptySet(),
    val offlineTracks: List<FfiTrack> = emptyList(),
    val pinnedTargets: List<FfiPinState> = emptyList(),
    val pinningTargets: Map<FfiPinTarget, PinDownloadProgress> = emptyMap(),
    val unpinningTargets: Set<FfiPinTarget> = emptySet(),
    val cacheStats: FfiCacheStats? = null,
    val outboxSummary: FfiOutboxSummary? = null,
    val isSyncing: Boolean = false,
    // Overlays & Sheets
    val showNowPlayingSheet: Boolean = false,
    val showLyricsPanel: Boolean = false,
    val lyricsData: TrackLyricsData? = null,
    val isFetchingLyrics: Boolean = false,
    val lyricsFetched: Boolean = false,
    val lyricsError: String? = null,
    val showQueueSheet: Boolean = false,
    val showConnectSheet: Boolean = false,
    val connectState: FfiConnectState? = null,
    val isConnectingConnectWs: Boolean = false,
    val controlledDeviceId: String? = null,
    val remoteTrackDetails: FfiTrack? = null,
    val remoteDiscoveryInfo: FfiDiscoveryTrack? = null,
    val remoteQueueTracks: List<FfiTrack> = emptyList(),
    val optimisticRemoteVolume: Float? = null,
    val optimisticRemoteMuted: Boolean? = null,
    val optimisticRemoteEndless: Boolean? = null,
    val showSettingsSheet: Boolean = false,
    val showTransfersSheet: Boolean = false,
    val transferSnapshot: FfiTransferSnapshot? = null,
    val isConnectingTransfersWs: Boolean = false,
    val matchPickerState: MatchPickerUiState? = null,
    val showChangePasswordDialog: Boolean = false,
    val passwordChangeInFlight: Boolean = false,
    val passwordChangeError: String? = null,
    val showCultureEditor: Boolean = false,
    val showAllMomentsSheet: Boolean = false,
    val showTimeCapsulesSheet: Boolean = false,
    val inlineMixPreview: InlineMixPreviewUi? = null,
    val selectedContainer: ContainerDetailUi? = null,
    val selectedMixDetail: MixDetailUi? = null,
    val addToPlaylistTrack: FfiTrack? = null,
    val playlistMutationInFlight: Boolean = false,
    val deletingPlaylistId: String? = null,
    val remoteAlbumDetail: RemoteAlbumDetailUi? = null,
    val remoteArtistDetail: RemoteArtistDetailUi? = null,
    val guardSheetPreview: DeleteGuardPreviewUi? = null,
    val albumGuardSheetPreview: AlbumDeleteGuardPreviewUi? = null,
    val albumDeleteInFlight: Boolean = false,
    val isLoadingGuard: Boolean = false,
    val pendingDrop: PendingDropAction? = null,
    val shareSheet: ShareSheetUiState? = null,
    val shareHistory: ShareHistoryUiState = ShareHistoryUiState(),
    val acceptShares: Boolean? = null,
    val acceptSharesLoading: Boolean = false,
    val acceptSharesSaving: Boolean = false,
    val acceptSharesError: String? = null,
    val notice: UiNotice? = null,
) {
    val snackbarMessage: String? get() = notice?.message
    val controlledDevice: FfiConnectDevice?
        get() = controlledDeviceId?.let { id ->
            connectState?.takeIf { it.connected }?.devices?.firstOrNull { it.deviceId == id }
        }
    val controlledSnapshot: FfiPlaybackSnapshot?
        get() {
            val id = controlledDeviceId ?: return null
            val st = connectState?.takeIf { it.connected } ?: return null
            return st.snapshots[id] ?: st.devices.firstOrNull { it.deviceId == id }?.snapshot
        }
    val isRemoteControlling: Boolean
        get() = controlledDevice != null
    val activePlayingMixSlug: String?
        get() = if (isRemoteControlling) {
            null
        } else {
            resolveActivePlayingMixSlug(
                isPlaying = playback.isPlaying,
                currentTrackId = playback.currentTrackId,
                playbackOrigin = playbackOrigin,
                sourceLabel = playback.sourceLabel,
                contextualMixes = contextualMixes,
                playlists = playlists,
            )
        }
    val activePlayingPlaylistId: String?
        get() = if (isRemoteControlling) {
            null
        } else {
            resolveActivePlayingPlaylistId(
                isPlaying = playback.isPlaying,
                currentTrackId = playback.currentTrackId,
                playbackOrigin = playbackOrigin,
                sourceLabel = playback.sourceLabel,
                contextualMixes = contextualMixes,
                playlists = playlists,
            )
        }
    val effectivePlayback: MediaPlaybackUiState
        get() {
            val dev = controlledDevice ?: return playback
            val snap = controlledSnapshot
            val details = remoteTrackDetails?.takeIf { snap?.songId != null && it.id == snap.songId }
            val discInfo = remoteDiscoveryInfo?.takeIf { snap?.songId != null && it.songId == snap.songId }
            val queueIds = when {
                snap == null -> emptyList()
                snap.queueTracks.isNotEmpty() -> snap.queueTracks.map { it.songId }
                else -> snap.queueSongIds
            }
            val activeRow = snap?.let(::activeRemoteQueueRow) ?: -1
            return MediaPlaybackUiState(
                currentTrackId = snap?.songId,
                title = snap?.title.orEmpty(),
                artist = snap?.artist.orEmpty(),
                album = snap?.album.orEmpty(),
                coverArtId = snap?.coverArtId ?: details?.coverArtId ?: snap?.songId,
                isPlaying = snap?.isPlaying ?: false,
                isBuffering = false,
                positionMs = snap?.positionMs?.toLong() ?: 0L,
                durationMs = snap?.durationMs?.toLong() ?: ((details?.durationSecs ?: 0L) * 1_000L),
                queueTrackIds = queueIds,
                currentIndex = activeRow,
                isPendingDiscovery = snap?.isPendingDiscovery ?: (discInfo != null),
                isStarred = details?.starred ?: false,
                userRating = details?.userRating?.toInt() ?: 0,
                isOfflineCached = false,
                sourceLabel = dev.name,
                offlineOnly = config.offlineOnly,
                librarySecondaryAction = playback.librarySecondaryAction,
                audioQualityProfile = playback.audioQualityProfile,
                endlessEnabled = optimisticRemoteEndless ?: (snap?.endless ?: false),
                endlessFeel = playback.endlessFeel,
                endlessBatchSize = playback.endlessBatchSize,
                endlessTriggerRemaining = playback.endlessTriggerRemaining,
                endlessIncludeDiscovery = playback.endlessIncludeDiscovery,
                isRemoteControlling = true,
                lastError = null,
            )
        }
    val effectiveShuffleEnabled: Boolean
        get() = if (isRemoteControlling) {
            controlledSnapshot?.shuffle ?: false
        } else {
            shuffleEnabled
        }
    val effectiveRepeatMode: Int
        get() = if (isRemoteControlling) {
            connectToMedia3RepeatMode(controlledSnapshot?.repeatMode ?: FfiConnectRepeatMode.OFF)
        } else {
            repeatMode
        }
    val effectiveEndlessEnabled: Boolean
        get() = if (isRemoteControlling) {
            optimisticRemoteEndless ?: (controlledSnapshot?.endless ?: false)
        } else {
            playback.endlessEnabled
        }
    val effectiveTrackDetails: FfiTrack?
        get() = if (isRemoteControlling) remoteTrackDetails else currentTrackDetails
    val effectiveDiscoveryInfo: FfiDiscoveryTrack?
        get() = if (isRemoteControlling) remoteDiscoveryInfo else currentDiscoveryInfo
    val effectiveQueueTracks: List<FfiTrack>
        get() = if (isRemoteControlling) remoteQueueTracks else queueTracks
    val effectiveActiveDisplayIndex: Int
        get() {
            if (!isRemoteControlling &&
                effectiveShuffleEnabled &&
                playback.shuffleOrder.size == effectiveQueueTracks.size &&
                playback.shuffleOrder.isNotEmpty()
            ) {
                val pos = playback.shuffleOrder.indexOf(playback.currentIndex)
                if (pos >= 0) return pos
            }
            return effectivePlayback.currentIndex
        }
    val effectiveQueueEntries: List<QueueTrack>
        get() {
            val tracks = effectiveQueueTracks
            if (isRemoteControlling) {
                return tracks.mapIndexed { idx, track ->
                    QueueTrack(
                        index = idx,
                        track = track,
                        displayIndex = idx,
                        isEndless = false,
                        reasonLabel = null,
                    )
                }
            }
            val metas = playback.queueTrackMetas
            val order = playback.shuffleOrder
            if (effectiveShuffleEnabled && order.size == tracks.size && order.isNotEmpty()) {
                return order.mapIndexedNotNull { pos, rawIdx ->
                    val track = tracks.getOrNull(rawIdx) ?: return@mapIndexedNotNull null
                    val meta = metas.getOrNull(rawIdx)?.takeIf { it.trackId == track.id }
                    QueueTrack(
                        index = rawIdx,
                        track = track,
                        displayIndex = pos,
                        isEndless = meta?.isEndless ?: false,
                        reasonLabel = meta?.reasonLabel,
                    )
                }
            }
            return tracks.mapIndexed { idx, track ->
                val meta = metas.getOrNull(idx)?.takeIf { it.trackId == track.id }
                QueueTrack(
                    index = idx,
                    track = track,
                    displayIndex = idx,
                    isEndless = meta?.isEndless ?: false,
                    reasonLabel = meta?.reasonLabel,
                )
            }
        }
    val effectiveRemoteVolume: Float
        get() = (optimisticRemoteVolume?.takeIf { it.isFinite() }
            ?: controlledSnapshot?.volume?.takeIf { it.isFinite() })
            ?.coerceIn(0f, 1f)
            ?: 1.0f
    val effectiveRemoteMuted: Boolean
        get() = optimisticRemoteMuted ?: (controlledSnapshot?.muted ?: false)
    val activeAcquisitionsCount: Int get() = acquiringStages.size
    val activeTransfersCount: Int
        get() = (transferSnapshot?.activeCount?.toInt() ?: 0) + acquiringStages.size
    val needsAttentionTransfersCount: Int
        get() = transferSnapshot?.needsAttentionCount?.toInt() ?: 0
    val pendingDiscoveryCount: Int get() = triageDeck.size
    val seasonalHeroMix: ContextualMixUi?
        get() = contextualMixes.firstOrNull { it.kind == "seasonal" && it.trackCount > 0 }
            ?: contextualMixes.firstOrNull { it.kind == "seasonal" && it.isPreparing }
            ?: contextualMixes.firstOrNull { !(it.kind == "seasonal" && it.trackCount == 0 && !it.isPreparing) }
    val rollingAndMomentMixes: List<ContextualMixUi>
        get() {
            val heroSlug = seasonalHeroMix?.slug?.takeIf(String::isNotBlank)?.let(::normalizeMixSlug)
            return contextualMixes.filterNot {
                (heroSlug != null && normalizeMixSlug(it.slug) == heroSlug) ||
                    (it.kind == "seasonal" && it.trackCount == 0 && !it.isPreparing)
            }
        }
    val userPlaylists: List<FfiPlaylist>
        get() = playlists.filter { it.kind == "user" }
    val editableUserPlaylists: List<FfiPlaylist>
        get() = playlists.filter { isOwnedStaticUserPlaylist(it, config.username) }
    fun preparingMixForPlaylist(playlist: FfiPlaylist): ContextualMixUi? {
        val plId = playlist.id.takeIf(String::isNotBlank)
        val plSlug = playlist.slug?.takeIf(String::isNotBlank)?.let(::normalizeMixSlug)
        return contextualMixes.firstOrNull { mix ->
            if (!mix.isPreparing) return@firstOrNull false
            val mixPlId = mix.navidromePlaylistId?.takeIf(String::isNotBlank)
            (plId != null && mixPlId != null && mixPlId == plId) ||
                (plSlug != null && isActiveMixSlug(plSlug, mix.slug)) ||
                mix.title.equals(playlist.name, ignoreCase = true)
        }
    }
    val discoveryAndMixPlaylists: List<FfiPlaylist>
        get() = playlists.filter { pl ->
            pl.kind != "user" &&
                !(pl.kind == "seasonal" && pl.songCount == 0L && preparingMixForPlaylist(pl) == null)
        }
    val preparingMixesForPlaylistList: List<ContextualMixUi>
        get() {
            val existingMixPlaylists = discoveryAndMixPlaylists
            return contextualMixes.filter { mix ->
                if (!mix.isPreparing) return@filter false
                val mixPlId = mix.navidromePlaylistId?.takeIf(String::isNotBlank)
                val alreadyRepresented = existingMixPlaylists.any { pl ->
                    (mixPlId != null && pl.id == mixPlId) ||
                        (pl.slug?.takeIf(String::isNotBlank)?.let { isActiveMixSlug(it, mix.slug) } == true) ||
                        pl.name.equals(mix.title, ignoreCase = true)
                }
                !alreadyRepresented
            }
        }
    val soulbeetMixPlaylists: List<FfiPlaylist>
        get() {
            val contextualPlaylistIds = contextualMixes
                .mapNotNull { it.navidromePlaylistId?.takeIf(String::isNotBlank) }
                .toSet()
            return playlists.filter { pl ->
                pl.kind in SOULBEET_MIX_KINDS &&
                    !(pl.kind == "seasonal" && pl.songCount == 0L && preparingMixForPlaylist(pl) == null) &&
                    pl.id !in contextualPlaylistIds
            }
        }
    val homeFallbackMixPlaylists: List<FfiPlaylist>
        get() {
            val shownPlaylistIds = buildSet {
                seasonalHeroMix?.navidromePlaylistId?.takeIf(String::isNotBlank)?.let(::add)
                rollingAndMomentMixes.mapNotNullTo(this) {
                    it.navidromePlaylistId?.takeIf(String::isNotBlank)
                }
            }
            val shownSlugs = buildSet {
                seasonalHeroMix?.slug?.takeIf(String::isNotBlank)?.let { add(normalizeMixSlug(it)) }
                rollingAndMomentMixes.mapNotNullTo(this) {
                    it.slug.takeIf(String::isNotBlank)?.let(::normalizeMixSlug)
                }
            }
            return playlists.filter { pl ->
                val plSlug = pl.slug?.takeIf(String::isNotBlank)?.let(::normalizeMixSlug)
                pl.kind in SOULBEET_MIX_KINDS &&
                    !(pl.kind == "seasonal" && pl.songCount == 0L) &&
                    pl.id !in shownPlaylistIds &&
                    (plSlug == null || plSlug !in shownSlugs)
            }
        }

    companion object {
        private val SOULBEET_MIX_KINDS = setOf("discovery", "seasonal", "moment", "smart")
    }
}

/**
 * Unified ViewModel for the Jetpack Compose mobile app, backed by [SoulbeetCoreProvider],
 * [SoulbeetMediaRepository.shared], [MediaControllerBridge], and [AppPreferencesStore].
 */
class MainViewModel(application: Application) : AndroidViewModel(application) {

    private val soulbeetApp: SoulbeetApplication? = application as? SoulbeetApplication
    private val appContext = application.applicationContext
    private val appScope: CoroutineScope =
        soulbeetApp?.appScope ?: CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val prefsStore: AppPreferencesStore =
        soulbeetApp?.preferencesStore ?: AppPreferencesStore(appContext)
    private val discoveryCache = DiscoveryCacheStore(application)
    private val apiClient = SoulbeetApiClient()
    private val ownsMediaAndConnect: Boolean = soulbeetApp == null
    private val mediaBridge: MediaControllerBridge =
        soulbeetApp?.mediaBridge ?: MediaControllerBridge(appContext)
    private val connectController: SoulbeetConnectController =
        soulbeetApp?.connectController ?: SoulbeetConnectController(
            appContext = appContext,
            appScope = appScope,
            mediaBridge = mediaBridge,
            mediaRepository = SoulbeetMediaRepository.shared,
        )
    val artAuthority: String = CoverArtContentProvider.authorityFor(appContext)

    private val _uiState = MutableStateFlow(
        AppUiState(
            config = PersistedAppConfig(
                oledMode = AppPreferencesStore.readOledModeSync(application),
            ),
        ),
    )
    val uiState: StateFlow<AppUiState> = _uiState.asStateFlow()

    private val _controlledDeviceId = MutableStateFlow<String?>(null)
    val controlledDeviceId: StateFlow<String?> = _controlledDeviceId.asStateFlow()

    private val _effectivePlaybackPositionMs = MutableStateFlow(0L)
    val playbackPositionMs: StateFlow<Long> = _effectivePlaybackPositionMs.asStateFlow()

    private val cachePolicyMutex = Mutex()
    private val sessionGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val librarySnapshotGen = java.util.concurrent.atomic.AtomicLong(0L)

    private val hiddenTriageIds = MutableStateFlow<Set<String>>(emptySet())
    private val inFlightTriageIds: MutableSet<String> = mutableSetOf()
    internal var mediaRepository: SoulbeetMediaRepository = SoulbeetMediaRepository.shared
    internal var coreClientProvider: () -> CoreClient? = { SoulbeetCoreProvider.getOrNull() }
    internal var removeTrackFromQueueAction: (String) -> Unit = { mediaBridge.removeTrackFromQueue(it) }
    internal var removeUpcomingTrackFromQueueAction: (String) -> Unit = {
        mediaBridge.removeUpcomingTrackFromQueue(it)
    }
    internal var skipNextAction: () -> Unit = { mediaBridge.skipNext() }
    internal var remoteCommandSender: (FfiConnectCommand) -> Unit = { sendRemoteCommand(it) }
    internal var dropAlbumAction: suspend (PersistedAppConfig, String, String, Boolean) -> Result<AlbumCurationResultUi> =
        { cfg, albumId, idempotencyKey, protectOnly ->
            apiClient.dropAlbum(
                config = cfg,
                albumId = albumId,
                idempotencyKey = idempotencyKey,
                protectOnly = protectOnly,
            )
        }
    internal var ioDispatcher: CoroutineDispatcher = Dispatchers.IO
    private var localSearchJob: Job? = null
    private var remoteSearchJob: Job? = null
    private val localSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val remoteSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var remoteAlbumJob: Job? = null
    private val remoteAlbumGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var remoteArtistJob: Job? = null
    private val remoteArtistGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var downloadAlbumJob: Job? = null
    private val downloadAlbumGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var bannerClearJob: Job? = null
    private var discoveryMetaJob: Job? = null
    private var discoverRefreshJob: Job? = null
    private val discoverRefreshGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var freshLocationMixesJob: Job? = null
    private var mixesBoundaryTimerJob: Job? = null
    private var coreDomainSyncJob: Job? = null
    private var mixesDomainSyncJob: Job? = null
    private var weatherMixesCoreSyncJob: Job? = null
    private var discoveryProgressPollJob: Job? = null
    private var lastHandledTerminalProgressKey: String? = null
    private var mixesBoundaryRetryAttempt: Int = 0
    private var lastServerEpoch: String? = null
    private var appliedRevisions: FfiDomainRevisions? = null
    private var mixesValidUntilUnixMs: Long? = null
    private var mixesLastLocalHour: Int? = null
    private var mixesLastLocalWeekday: Int? = null
    private var mixesLastDateKey: String? = null
    private val contextualMixesGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val cultureProfileGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var steerJob: Job? = null
    private val steerJobGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var cultureUpdateJob: Job? = null
    private var offlineToggleJob: Job? = null
    private var lastDiscoveryConfigKey: DiscoveryConfigKey? = null
    private var mixDetailJob: Job? = null
    private val mixDetailGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var inlinePreviewJob: Job? = null
    private val inlinePreviewGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var containerDetailJob: Job? = null
    private var albumGuardPreviewJob: Job? = null
    private val albumGuardPreviewGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val containerDetailGeneration = java.util.concurrent.atomic.AtomicLong(0L)
    private var libraryTracksJob: Job? = null
    private var libraryTracksActionJob: Job? = null
    private val libraryTracksGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var activeTrackDetailsJob: Job? = null
    private val activeTrackDetailsGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var remotePositionTickerJob: Job? = null
    private var remoteSnapshotReceivedWallMs: Long? = null
    private var lastRemoteSnapshotKey: String? = null
    private var optimisticRemoteSeek: Pair<Long, Long>? = null
    private var userDismissedRemoteAutoForDeviceId: String? = null
    private val remoteSnapshotHydrator = RemoteSnapshotHydrator(
        scope = viewModelScope,
        ioDispatcher = Dispatchers.IO,
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        isStillControlled = { expectedId -> _controlledDeviceId.value == expectedId },
        onApplyImmediateQueue = { immediateQueue ->
            _uiState.update { it.copy(remoteQueueTracks = immediateQueue) }
        },
        onClearDetails = {
            _uiState.update {
                it.copy(
                    remoteTrackDetails = null,
                    remoteDiscoveryInfo = null,
                    remoteQueueTracks = emptyList(),
                )
            }
        },
        onApplyHydrated = { trackDetail, discoveryInfo, enrichedQueue ->
            _uiState.update {
                it.copy(
                    remoteTrackDetails = trackDetail,
                    remoteDiscoveryInfo = discoveryInfo,
                    remoteQueueTracks = enrichedQueue,
                )
            }
        },
    )
    private var transferSyncJob: Job? = null
    private val pendingImportedTitles = mutableListOf<String>()
    private var coverArtWarmJob: Job? = null
    private var lyricsJob: Job? = null
    private var lyricsFetchSeq: Long = 0L
    private val pinOperationJobs = ConcurrentHashMap<FfiPinTarget, Job>()

    private val shareController = ShareController(
        scope = viewModelScope,
        readState = { _uiState.value },
        updateState = { transform -> _uiState.update(transform) },
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        onNotice = { msg, isError -> showNotice(msg, isError = isError) },
    )

    private val undoController = PendingDropUndoController(
        timerScope = viewModelScope,
        commitScope = appScope,
        onCommit = { action -> commitDropMutation(action) },
        onUndo = { action ->
            if (action.trackId.isNotBlank()) {
                mediaRepository.removePendingDropTrackId(action.trackId)
            }
            val keysToRestore = listOfNotNull(action.trackId, action.discoveryTrackId)
                .filter { it.isNotBlank() }
                .toSet()
            if (keysToRestore.isNotEmpty()) {
                hiddenTriageIds.update { it - keysToRestore }
            }
            viewModelScope.launch { refreshLibrarySnapshot() }
            showNotice("Restored \"${action.title}\"")
        },
    )

    init {
        mediaBridge.connect()

        // Observe persisted preferences (OLED, Offline Only, Auto secondary action, recent searches).
        viewModelScope.launch {
            var previousConfig: PersistedAppConfig? = null
            prefsStore.configFlow.collectLatest { cfg ->
                val prev = previousConfig
                previousConfig = cfg
                _uiState.update {
                    it.copy(
                        config = cfg,
                        liveWeatherLocationEnabled = cfg.liveWeatherLocationEnabled,
                    )
                }
                if (prev?.deviceId != cfg.deviceId && cfg.deviceId.isNotBlank()) {
                    _uiState.value.connectState?.let { onConnectStateUpdated(it) }
                }
                SoulbeetMediaRepository.shared.setOfflineOnly(cfg.offlineOnly)
                SoulbeetMediaRepository.shared.setLibrarySecondaryAction(cfg.librarySecondaryAction)
                SoulbeetMediaRepository.shared.setAudioQualityProfile(cfg.toQualityProfile())
                SoulbeetMediaRepository.shared.setReplayGainMode(
                    ReplayGainMode.fromStorageKey(cfg.replayGainMode),
                )
                SoulbeetMediaRepository.shared.setReplayGainPreampDb(cfg.replayGainPreampDb)
                val core = SoulbeetCoreProvider.getOrNull()
                core?.setOfflineOnly(cfg.offlineOnly)
                if (core != null && !cfg.liveWeatherLocationEnabled) {
                    runCatching { core.setWeatherCoordinates(null, null) }
                }
                if (cfg.isConfigured && !cfg.offlineOnly) {
                    if (core != null && (
                            _uiState.value.connectState?.connected != true ||
                                _uiState.value.transferSnapshot?.connected != true
                            )
                    ) {
                        connectWsIfOnline(core, cfg)
                    }
                    val stateSnap = _uiState.value
                    val isBootOrInitialSync = stateSnap.isBooting || stateSnap.isCompletingInitialSync
                    val transitionedToOnline = prev != null && prev.offlineOnly && !cfg.offlineOnly
                    val transitionedToConfigured = prev != null && !prev.isConfigured && cfg.isConfigured
                    val accountChanged = prev != null && (
                        prev.serverUrl != cfg.serverUrl || prev.username != cfg.username
                        )
                    val weatherLocationChanged = prev != null &&
                        prev.liveWeatherLocationEnabled != cfg.liveWeatherLocationEnabled
                    if (!isBootOrInitialSync &&
                        (transitionedToOnline || transitionedToConfigured || accountChanged || weatherLocationChanged)
                    ) {
                        val requestedKey = DiscoveryConfigKey.from(cfg)
                        if (lastDiscoveryConfigKey != requestedKey) {
                            refreshRemoteDiscoveryData(cfg)
                        }
                    }
                }
            }
        }

        // Observe shared playback state from SoulbeetMediaLibraryService.
        viewModelScope.launch {
            SoulbeetMediaRepository.shared.playbackState.collectLatest { pb ->
                val prevState = _uiState.value
                val prev = prevState.playback
                val trackChanged = pb.currentTrackId != prev.currentTrackId
                val queueChanged = pb.queueTrackIds != prev.queueTrackIds

                // If local ExoPlayer starts playing (e.g. from notification, Android Auto, or handoff),
                // exit Remote Control Mode automatically so the UI mirrors local playback.
                if (pb.isPlaying && !prev.isPlaying && _controlledDeviceId.value != null) {
                    setControlledDeviceInternal(null, clearDismissed = true)
                }

                val (nextOrigin, nextPending) = reconcilePlaybackOrigin(
                    currentOrigin = prevState.playbackOrigin,
                    pendingDispatch = pendingOriginDispatch,
                    prevPlayback = prev,
                    newPlayback = pb,
                )
                pendingOriginDispatch = nextPending
                if (nextOrigin != prevState.playbackOrigin) {
                    _uiState.update { it.copy(playbackOrigin = nextOrigin) }
                }

                if (trackChanged || queueChanged) {
                    loadActiveTrackDetails(
                        pb = pb,
                        trackChanged = trackChanged,
                        queueChanged = queueChanged,
                    )
                } else {
                    _uiState.update { state -> state.copy(playback = pb) }
                }
            }
        }

        // Mirror local playback position when not in Remote Control Mode.
        viewModelScope.launch {
            mediaBridge.playbackPositionMs.collect { pos ->
                if (_controlledDeviceId.value == null) {
                    _effectivePlaybackPositionMs.value = pos
                }
            }
        }

        // Observe Application-scoped Connect & Transfers controller state.
        viewModelScope.launch {
            connectController.connectState.collect { st ->
                onConnectStateUpdated(st)
            }
        }
        viewModelScope.launch {
            connectController.isConnectingConnectWs.collect { connecting ->
                _uiState.update { it.copy(isConnectingConnectWs = connecting) }
            }
        }
        viewModelScope.launch {
            connectController.transferSnapshot.collect { snap ->
                _uiState.update { it.copy(transferSnapshot = snap) }
            }
        }
        viewModelScope.launch {
            connectController.isConnectingTransfersWs.collect { connecting ->
                _uiState.update { it.copy(isConnectingTransfersWs = connecting) }
            }
        }
        viewModelScope.launch {
            connectController.cacheStats.collect { stats ->
                if (stats != null) {
                    _uiState.update { it.copy(cacheStats = stats) }
                }
            }
        }
        viewModelScope.launch {
            connectController.events.collect { event ->
                when (event) {
                    is ConnectControllerEvent.SyncCompleted -> {
                        refreshLibrarySnapshot()
                        mediaRepository.notifyMixesSynced()
                    }
                    is ConnectControllerEvent.OutboxDrained -> refreshOutboxAndCacheStats()
                    is ConnectControllerEvent.TransferImported -> onTransferImportedDebounced(event.title)
                    is ConnectControllerEvent.RevisionsSync -> onRevisionsSync(event.serverEpoch, event.revisions)
                    is ConnectControllerEvent.DomainChanged -> onDomainChanged(
                        domain = event.domain,
                        rev = event.rev,
                        curationPatch = event.curationPatch,
                    )
                    is ConnectControllerEvent.Notice -> showNotice(event.message, isError = event.isError)
                    is ConnectControllerEvent.PlaybackHandedOffLocally -> {
                        setControlledDeviceInternal(null, clearDismissed = true)
                        val curQueueIds = _uiState.value.playback.queueTrackIds
                        if (event.queueIds.isEmpty() || curQueueIds == event.queueIds) {
                            pendingOriginDispatch = null
                            _uiState.update { it.copy(playbackOrigin = PlaybackOrigin.NonMix) }
                        } else {
                            recordPlaybackDispatch(
                                origin = PlaybackOrigin.NonMix,
                                expectedSourceLabel = event.sourceLabel,
                                expectedQueueIds = event.queueIds,
                                commitImmediately = true,
                            )
                        }
                    }
                }
            }
        }

        viewModelScope.launch {
            mediaBridge.shuffleEnabled.collectLatest { sh ->
                _uiState.update { it.copy(shuffleEnabled = sh) }
            }
        }
        viewModelScope.launch {
            mediaBridge.repeatMode.collectLatest { rm ->
                _uiState.update { it.copy(repeatMode = rm) }
            }
        }
        viewModelScope.launch {
            undoController.pending.collectLatest { pending ->
                _uiState.update { it.copy(pendingDrop = pending) }
            }
        }

        // Boot core & hydrate local SQLite + discovery cache before flipping isBooting = false.
        viewModelScope.launch {
            var snapshotCfg = _uiState.value.config
            var core: CoreClient? = null
            var bootCompleted = false
            try {
                snapshotCfg = withContext(Dispatchers.IO) { prefsStore.getSnapshot() }
                val cachedDiscovery = if (snapshotCfg.isConfigured) {
                    withContext(Dispatchers.IO) {
                        runCatching {
                            discoveryCache.load(snapshotCfg.serverUrl, snapshotCfg.username)
                        }.getOrNull()
                    }
                } else {
                    null
                }
                val cachedMixes = cachedDiscovery?.mixes?.let { mixes ->
                    sanitizeCachedMixesForBoot(mixes, offlineOnly = snapshotCfg.offlineOnly)
                }
                if (cachedDiscovery != null) {
                    mixesValidUntilUnixMs = cachedDiscovery.validUntilUnixMs
                    mixesLastLocalHour = cachedDiscovery.localHour
                    mixesLastLocalWeekday = cachedDiscovery.localWeekday
                    mixesLastDateKey = cachedDiscovery.dateKey
                }
                _uiState.update { state ->
                    state.copy(
                        config = snapshotCfg,
                        liveWeatherLocationEnabled = snapshotCfg.liveWeatherLocationEnabled,
                        contextualMixes = cachedMixes ?: state.contextualMixes,
                        cultureProfile = cachedDiscovery?.cultureProfile ?: state.cultureProfile,
                        hasLoadedDiscoveryMeta = if (snapshotCfg.isConfigured) {
                            cachedMixes != null || snapshotCfg.offlineOnly
                        } else {
                            state.hasLoadedDiscoveryMeta
                        },
                        hasLoadedCultureProfile = if (snapshotCfg.isConfigured) {
                            cachedDiscovery?.cultureProfile != null || snapshotCfg.offlineOnly
                        } else {
                            state.hasLoadedCultureProfile
                        },
                    )
                }
                core = if (snapshotCfg.isConfigured) {
                    withContext(Dispatchers.IO) { SoulbeetCoreProvider.awaitOrNull() }
                } else {
                    null
                }
                if (core != null) {
                    attachCoreListener(core)
                    pushWeatherCoordinatesToCore(core, snapshotCfg)
                    refreshEndlessSettingsFromCore(core)
                    refreshLibrarySnapshot()
                    val activePb = _uiState.value.playback
                    if (!activePb.currentTrackId.isNullOrBlank() &&
                        (_uiState.value.currentTrackDetails == null ||
                            (activePb.queueTrackIds.isNotEmpty() && _uiState.value.queueTracks.isEmpty()))
                    ) {
                        loadActiveTrackDetails(
                            pb = activePb,
                            trackChanged = false,
                            queueChanged = activePb.queueTrackIds.isNotEmpty(),
                        )
                    }
                }
                bootCompleted = true
            } catch (ce: CancellationException) {
                throw ce
            } catch (e: Exception) {
                android.util.Log.w("SoulbeetBoot", "Initial boot hydration failed", e)
            } finally {
                _uiState.update {
                    it.copy(
                        isBooting = false,
                        hasLoadedLibrarySnapshot = if (it.config.isConfigured && SoulbeetCoreProvider.getOrNull() == null) {
                            true
                        } else {
                            it.hasLoadedLibrarySnapshot
                        },
                    )
                }
            }
            if (bootCompleted) {
                if (snapshotCfg.isConfigured && !snapshotCfg.offlineOnly) {
                    refreshRemoteDiscoveryData(snapshotCfg)
                }
                val readyCore = core
                if (readyCore != null) {
                    connectWsIfOnline(readyCore, snapshotCfg)
                }
            }
        }
    }

    override fun onCleared() {
        // Flush any in-flight 5-second Undo drop on application scope using identical PendingDropMode logic.
        stopDiscoveryProgressPolling()
        shareController.cancelAll()
        pinOperationJobs.values.forEach { it.cancel() }
        pinOperationJobs.clear()
        remotePositionTickerJob?.cancel()
        remotePositionTickerJob = null
        undoController.flushAsync()
        // Keep SoulbeetApplication's Connect listener & MediaControllerBridge alive in the background!
        // Only tear down when MainViewModel created standalone instances (e.g. unit tests).
        if (ownsMediaAndConnect) {
            connectController.detachAndDisconnect()
            mediaBridge.release()
        }
        super.onCleared()
    }

    // =========================================================================
    // Onboarding & Session Connection (Verify BEFORE Persisting!)
    // =========================================================================

    fun connectWithPassword(serverUrl: String, username: String, password: String) {
        if (serverUrl.isBlank() || username.isBlank() || password.isEmpty()) {
            _uiState.update { it.copy(connectError = "Server URL, username, and password are required.") }
            return
        }
        viewModelScope.launch {
            _uiState.update { it.copy(isConnecting = true, connectError = null) }
            val loginResult = apiClient.login(serverUrl, username, password)
            loginResult.fold(
                onSuccess = { login ->
                    completeSessionSetup(
                        serverUrl = SoulbeetApiClient.normalizeBaseUrl(serverUrl),
                        authKind = login.authKind,
                        authToken = login.token,
                        username = login.username,
                    )
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            isConnecting = false,
                            connectError = err.localizedMessage ?: "Unable to connect to server",
                        )
                    }
                },
            )
        }
    }

    fun connectWithToken(serverUrl: String, rawToken: String, isBearer: Boolean) {
        val parsed = SoulbeetApiClient.parseTokenInput(rawToken, defaultIsBearer = isBearer)
        if (serverUrl.isBlank() || parsed.token.isBlank()) {
            _uiState.update { it.copy(connectError = "Server URL and token are required.") }
            return
        }
        viewModelScope.launch {
            _uiState.update { it.copy(isConnecting = true, connectError = null) }
            val normalized = runCatching { SoulbeetApiClient.normalizeBaseUrl(serverUrl) }
                .getOrElse { err ->
                    _uiState.update { it.copy(isConnecting = false, connectError = err.localizedMessage) }
                    return@launch
                }
            completeSessionSetup(
                serverUrl = normalized,
                authKind = parsed.authKind,
                authToken = parsed.token,
                username = "",
            )
        }
    }

    /**
     * Validates candidate credentials via `fetchBootstrap()` BEFORE persisting to DataStore so an
     * invalid token or unreachable server never locks the user past OnboardingScreen.
     */
    private suspend fun completeSessionSetup(
        serverUrl: String,
        authKind: StoredAuthKind,
        authToken: String,
        username: String,
    ) {
        try {
            val baseSnapshot = prefsStore.getSnapshot()
            val candidateConfig = baseSnapshot.copy(
                serverUrl = serverUrl,
                authKind = authKind,
                authToken = authToken,
                username = username,
            )

            val (core, bootstrap) = withContext(Dispatchers.IO) {
                SoulbeetCoreProvider.clear(closeExisting = true)
                val opened = SoulbeetCoreProvider.open(candidateConfig.toFfiClientConfig(appContext))
                val boot = try {
                    opened.fetchBootstrap()
                } catch (e: Exception) {
                    runCatching { opened.shutdown() }
                    SoulbeetCoreProvider.clear(closeExisting = true)
                    SoulbeetCoreProvider.markUnconfigured()
                    throw e
                }
                if (boot == null) {
                    runCatching { opened.shutdown() }
                    SoulbeetCoreProvider.clear(closeExisting = true)
                    SoulbeetCoreProvider.markUnconfigured()
                    throw IllegalStateException("Server did not return a valid client bootstrap payload.")
                }
                boot.navidrome?.let { opened.setNavidromeCredentials(it) }
                opened to boot
            }

            // Verified! Persist session + Navidrome credentials only now.
            val resolvedUser = bootstrap.username.ifBlank { username }
            sessionGen.incrementAndGet()
            stopDiscoveryProgressPolling()
            lastHandledTerminalProgressKey = null
            _uiState.update { it.copy(isCompletingInitialSync = true) }
            var sessionSaved = false
            try {
                try {
                    prefsStore.saveSession(
                        serverUrl = serverUrl,
                        authKind = authKind,
                        authToken = authToken,
                        username = resolvedUser,
                        navidrome = bootstrap.navidrome,
                    )
                    sessionSaved = true
                } catch (e: Exception) {
                    withContext(Dispatchers.IO) {
                        runCatching { core.shutdown() }
                        SoulbeetCoreProvider.clear(closeExisting = true)
                        SoulbeetCoreProvider.markUnconfigured()
                    }
                    throw e
                }

                attachCoreListener(core)
                runCatching {
                    SoulbeetWorkScheduler.schedulePeriodicSync(
                        context = appContext,
                        qualityProfile = baseSnapshot.qualityProfileKey,
                    )
                }.onFailure { err ->
                    android.util.Log.w("SoulbeetSync", "Failed to schedule periodic sync", err)
                }

                val savedConfig = candidateConfig.copy(
                    username = resolvedUser,
                    navidrome = bootstrap.navidrome ?: candidateConfig.navidrome,
                )
                _uiState.update {
                    it.copy(
                        config = savedConfig,
                        isConnecting = false,
                        connectError = null,
                        isSyncing = true,
                    )
                }
                val syncSucceeded = withContext(Dispatchers.IO) {
                    pushWeatherCoordinatesToCore(core, savedConfig)
                    runCatching { core.syncNow(forceFull = false) }.isSuccess
                }
                _uiState.update { it.copy(isSyncing = false) }
                if (syncSucceeded) {
                    mediaRepository.notifyMixesSynced()
                    warmCoverArtInBackground(core)
                }
                refreshLibrarySnapshot()
                refreshRemoteDiscoveryData(savedConfig)
                connectWsIfOnline(core, savedConfig)
                showNotice("Connected to Soulbeet")
            } finally {
                _uiState.update {
                    it.copy(
                        isCompletingInitialSync = false,
                        hasLoadedLibrarySnapshot = if (sessionSaved && !it.hasLoadedLibrarySnapshot) {
                            true
                        } else {
                            it.hasLoadedLibrarySnapshot
                        },
                    )
                }
            }
        } catch (ce: CancellationException) {
            throw ce
        } catch (e: Exception) {
            _uiState.update {
                it.copy(
                    isConnecting = false,
                    isSyncing = false,
                    isCompletingInitialSync = false,
                    connectError = e.localizedMessage ?: "Connection bootstrap failed",
                )
            }
        }
    }

    fun disconnectSession() {
        val currentConfig = _uiState.value.config
        sessionGen.incrementAndGet()
        SoulbeetCoreProvider.getOrNull()?.let { core ->
            runCatching { core.setWeatherCoordinates(null, null) }
        }
        viewModelScope.launch {
            offlineToggleJob?.cancel()
            offlineToggleJob = null
            localSearchJob?.cancel()
            localSearchGen.incrementAndGet()
            remoteSearchJob?.cancel()
            remoteSearchGen.incrementAndGet()
            remoteAlbumJob?.cancel()
            remoteAlbumGen.incrementAndGet()
            remoteArtistJob?.cancel()
            remoteArtistGen.incrementAndGet()
            downloadAlbumJob?.cancel()
            downloadAlbumGen.incrementAndGet()
            containerDetailJob?.cancel()
            containerDetailJob = null
            containerDetailGeneration.incrementAndGet()
            mixDetailJob?.cancel()
            mixDetailJob = null
            mixDetailGen.incrementAndGet()
            albumGuardPreviewJob?.cancel()
            albumGuardPreviewJob = null
            albumGuardPreviewGen.incrementAndGet()
            libraryTracksJob?.cancel()
            libraryTracksJob = null
            libraryTracksActionJob?.cancel()
            libraryTracksActionJob = null
            libraryTracksGen.incrementAndGet()
            librarySnapshotGen.incrementAndGet()
            discoveryMetaJob?.cancel()
            discoveryMetaJob = null
            discoverRefreshJob?.cancel()
            discoverRefreshJob = null
            discoverRefreshGen.incrementAndGet()
            freshLocationMixesJob?.cancel()
            freshLocationMixesJob = null
            mixesBoundaryTimerJob?.cancel()
            mixesBoundaryTimerJob = null
            coreDomainSyncJob?.cancel()
            coreDomainSyncJob = null
            mixesDomainSyncJob?.cancel()
            mixesDomainSyncJob = null
            weatherMixesCoreSyncJob?.cancel()
            weatherMixesCoreSyncJob = null
            stopDiscoveryProgressPolling()
            lastHandledTerminalProgressKey = null
            mixesBoundaryRetryAttempt = 0
            lastServerEpoch = null
            appliedRevisions = null
            mixesValidUntilUnixMs = null
            mixesLastLocalHour = null
            mixesLastLocalWeekday = null
            mixesLastDateKey = null
            contextualMixesGen.incrementAndGet()
            cultureProfileGen.incrementAndGet()
            steerJob?.cancel()
            steerJob = null
            steerJobGen.incrementAndGet()
            cultureUpdateJob?.cancel()
            cultureUpdateJob = null
            lastDiscoveryConfigKey = null
            lyricsJob?.cancel()
            lyricsJob = null
            lyricsFetchSeq++
            activeTrackDetailsJob?.cancel()
            activeTrackDetailsJob = null
            activeTrackDetailsGen.incrementAndGet()
            remoteSnapshotHydrator.clear(clearUiState = false)
            remotePositionTickerJob?.cancel()
            remotePositionTickerJob = null
            _controlledDeviceId.value = null
            SoulbeetMediaRepository.shared.setRemoteControlling(false)
            userDismissedRemoteAutoForDeviceId = null
            connectController.cancelDialJobs(clearConnectState = true)
            transferSyncJob?.cancel()
            transferSyncJob = null
            coverArtWarmJob?.cancel()
            coverArtWarmJob = null
            pinOperationJobs.values.forEach { it.cancel() }
            pinOperationJobs.clear()
            shareController.reset()
            pendingOriginDispatch = null
            _uiState.update {
                it.copy(
                    playbackOrigin = PlaybackOrigin.NonMix,
                    showSettingsSheet = false,
                    showNowPlayingSheet = false,
                    showConnectSheet = false,
                    controlledDeviceId = null,
                    remoteTrackDetails = null,
                    remoteDiscoveryInfo = null,
                    remoteQueueTracks = emptyList(),
                    optimisticRemoteVolume = null,
                    optimisticRemoteMuted = null,
                    isConnectingConnectWs = false,
                    isConnectingTransfersWs = false,
                    isRefreshingDiscovery = false,
                    pinningTargets = emptyMap(),
                    unpinningTargets = emptySet(),
                )
            }
            undoController.undo()
            mediaBridge.stopAndClear()
            SoulbeetMediaRepository.shared.clearActiveTrack()

            withContext(Dispatchers.IO) {
                // 1. Best-effort server logout
                runCatching { apiClient.logout(currentConfig) }

                // 2. Cancel scheduled background sync & auto-cache jobs
                runCatching {
                    val wm = WorkManager.getInstance(appContext)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_PERIODIC_SYNC)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_PERIODIC_AUTO_CACHE)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_IMMEDIATE_OUTBOX_DRAIN)
                    wm.cancelUniqueWork(WORK_IMMEDIATE_AUTO_CACHE)
                }

                // 3. Shutdown and release CoreClient
                SoulbeetCoreProvider.getOrNull()?.let { core ->
                    connectController.detachAndDisconnect(core)
                    runCatching { core.disconnectWs() }
                    runCatching { core.disconnectTransfersWs() }
                    runCatching { core.shutdown() }
                }
                SoulbeetCoreProvider.clear(closeExisting = true)
                SoulbeetCoreProvider.markUnconfigured()

                // 4. Wipe local SQLite mirror/outbox and offline caches so another user never sees previous account data
                val dbDir = File(appContext.filesDir, "soulbeet_core")
                listOf("client_core.db", "client_core.db-wal", "client_core.db-shm").forEach { name ->
                    runCatching { File(dbDir, name).delete() }
                }
                runCatching {
                    File(appContext.filesDir, "audio_cache").listFiles()?.forEach { it.deleteRecursively() }
                }
                runCatching {
                    File(appContext.cacheDir, "cover_art").listFiles()?.forEach { it.deleteRecursively() }
                }
                runCatching { discoveryCache.clear() }

                // 5. Clear stored session credentials
                prefsStore.clearSession()
            }

            transferSyncJob?.cancel()
            transferSyncJob = null
            pendingImportedTitles.clear()
            connectController.cancelDialJobs(clearConnectState = true)
            hiddenTriageIds.value = emptySet()
            inFlightTriageIds.clear()
            _uiState.update {
                AppUiState(
                    isBooting = false,
                    hasLoadedLibrarySnapshot = false,
                    hasLoadedDiscoveryMeta = false,
                    hasLoadedCultureProfile = false,
                    isCompletingInitialSync = false,
                    isConnectingConnectWs = false,
                    isConnectingTransfersWs = false,
                    isLoadingQueue = false,
                    contextualMixes = emptyList(),
                    cultureProfile = null,
                    config = it.config.copy(
                        authKind = StoredAuthKind.NONE,
                        authToken = "",
                        username = "",
                        navidrome = null,
                    ),
                    liveWeatherLocationEnabled = it.config.liveWeatherLocationEnabled,
                )
            }
        }
    }

    // =========================================================================
    // Navigation & Global Controls
    // =========================================================================

    fun selectTab(tab: AppTab) {
        _uiState.update { it.copy(selectedTab = tab) }
        val snap = _uiState.value
        if (tab == AppTab.DISCOVER &&
            (snap.contextualMixes.isEmpty() || snap.cultureProfile == null) &&
            discoveryMetaJob?.isActive != true
        ) {
            refreshRemoteDiscoveryData(snap.config)
        }
    }

    fun retryCultureProfile() {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        _uiState.update {
            if (it.cultureProfile == null) it.copy(hasLoadedCultureProfile = false) else it
        }
        refreshRemoteDiscoveryData(cfg)
    }

    fun toggleOfflineOnly() {
        val next = !_uiState.value.config.offlineOnly
        val previousJob = offlineToggleJob
        previousJob?.cancel()
        if (next) {
            remoteSearchJob?.cancel()
            remoteSearchGen.incrementAndGet()
            remoteAlbumJob?.cancel()
            remoteAlbumGen.incrementAndGet()
            remoteArtistJob?.cancel()
            remoteArtistGen.incrementAndGet()
            downloadAlbumJob?.cancel()
            downloadAlbumGen.incrementAndGet()
            discoveryMetaJob?.cancel()
            discoveryMetaJob = null
            discoverRefreshJob?.cancel()
            discoverRefreshJob = null
            discoverRefreshGen.incrementAndGet()
            freshLocationMixesJob?.cancel()
            freshLocationMixesJob = null
            mixesBoundaryTimerJob?.cancel()
            mixesBoundaryTimerJob = null
            coreDomainSyncJob?.cancel()
            coreDomainSyncJob = null
            mixesDomainSyncJob?.cancel()
            mixesDomainSyncJob = null
            weatherMixesCoreSyncJob?.cancel()
            weatherMixesCoreSyncJob = null
            stopDiscoveryProgressPolling()
            mixesBoundaryRetryAttempt = 0
            contextualMixesGen.incrementAndGet()
            cultureProfileGen.incrementAndGet()
            steerJob?.cancel()
            steerJob = null
            steerJobGen.incrementAndGet()
            cultureUpdateJob?.cancel()
            cultureUpdateJob = null
            lastDiscoveryConfigKey = null
            transferSyncJob?.cancel()
            transferSyncJob = null
            pendingImportedTitles.clear()
            setControlledDeviceInternal(null, clearDismissed = true)
            connectController.cancelDialJobs(clearConnectState = true)
            shareController.onEnterOfflineMode()
        }
        _uiState.update { state ->
            val nextMixes = if (next) {
                sanitizeCachedMixesForBoot(state.contextualMixes, offlineOnly = true)
            } else {
                state.contextualMixes
            }
            state.copy(
                config = state.config.copy(offlineOnly = next),
                contextualMixes = nextMixes,
                selectedMixDetail = syncSelectedMixDetail(state.selectedMixDetail, nextMixes),
                hasLoadedDiscoveryMeta = if (next) true else state.hasLoadedDiscoveryMeta,
                hasLoadedCultureProfile = if (next) true else state.hasLoadedCultureProfile,
                isRefreshingDiscovery = if (next) false else state.isRefreshingDiscovery,
                steeringInFlight = if (next) false else state.steeringInFlight,
                connectState = if (next) null else state.connectState,
                controlledDeviceId = if (next) null else state.controlledDeviceId,
                remoteTrackDetails = if (next) null else state.remoteTrackDetails,
                remoteDiscoveryInfo = if (next) null else state.remoteDiscoveryInfo,
                remoteQueueTracks = if (next) emptyList() else state.remoteQueueTracks,
                optimisticRemoteVolume = if (next) null else state.optimisticRemoteVolume,
                optimisticRemoteMuted = if (next) null else state.optimisticRemoteMuted,
                isConnectingConnectWs = if (next) false else state.isConnectingConnectWs,
                transferSnapshot = if (next) null else state.transferSnapshot,
                isConnectingTransfersWs = if (next) false else state.isConnectingTransfersWs,
                matchPickerState = if (next) null else state.matchPickerState,
                isSearchingRemote = if (next) false else state.isSearchingRemote,
                remoteSearchError = if (next) null else state.remoteSearchError,
                remoteAlbumDetail = if (next) null else state.remoteAlbumDetail,
                remoteArtistDetail = if (next) null else state.remoteArtistDetail,
            )
        }
        offlineToggleJob = viewModelScope.launch {
            previousJob?.join()
            ensureActive()
            prefsStore.setOfflineOnly(next)
            val core = SoulbeetCoreProvider.getOrNull()
            core?.setOfflineOnly(next)
            SoulbeetMediaRepository.shared.setOfflineOnly(next)

            if (next) {
                withContext(Dispatchers.IO) {
                    runCatching { core?.disconnectWs() }
                    runCatching { core?.disconnectTransfersWs() }
                }
            } else if (core != null) {
                connectWsIfOnline(core)
                SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                shareController.onReturnOnline()
            }

            val shouldReloadTracks = _uiState.value.libraryCategory == LibraryCategory.TRACKS ||
                _uiState.value.libraryTracks.isNotEmpty()
            refreshLibrarySnapshot(refreshTracks = !shouldReloadTracks)
            if (shouldReloadTracks) {
                loadLibraryTracks(reset = true)
            }
            val activeQuery = _uiState.value.searchQuery.trim()
            if (activeQuery.isNotEmpty()) {
                launchSplitSearch(query = activeQuery, localDelayMs = 0L, remoteDelayMs = 0L, isOfflineOnly = next)
            }
            showNotice(if (next) "Offline Only mode active" else "Back online")
        }
    }

    fun toggleOledMode(enabled: Boolean) {
        viewModelScope.launch { prefsStore.setOledMode(enabled) }
    }

    fun setLibrarySecondaryAction(action: LibrarySecondaryAction) {
        viewModelScope.launch {
            prefsStore.setLibrarySecondaryAction(action)
            SoulbeetMediaRepository.shared.setLibrarySecondaryAction(action)
        }
    }

    fun setAudioQualityProfile(profileKey: String) {
        viewModelScope.launch {
            prefsStore.setQualityProfile(profileKey)
            val parsed = parseAudioQualityProfile(profileKey)
            SoulbeetMediaRepository.shared.setAudioQualityProfile(parsed)
            runCatching {
                SoulbeetWorkScheduler.schedulePeriodicSync(
                    context = appContext,
                    qualityProfile = profileKey,
                )
            }
        }
    }

    fun setReplayGainMode(modeKey: String) {
        val mode = ReplayGainMode.fromStorageKey(modeKey)
        SoulbeetMediaRepository.shared.setReplayGainMode(mode)
        viewModelScope.launch {
            prefsStore.setReplayGainMode(mode.storageKey)
        }
    }

    fun setReplayGainPreampDb(preampDb: Float) {
        val sanitized = ReplayGainCalculator.sanitizePreampDb(preampDb)
        SoulbeetMediaRepository.shared.setReplayGainPreampDb(sanitized)
        viewModelScope.launch {
            prefsStore.setReplayGainPreampDb(sanitized)
        }
    }

    private fun refreshEndlessSettingsFromCore(core: CoreClient) {
        viewModelScope.launch(Dispatchers.IO) {
            val settings = runCatching { core.getEndlessSettings() }.getOrNull() ?: return@launch
            val feelKey = endlessFeelToKey(settings.feel)
            val batchSize = settings.batchSize.toInt().coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
            val triggerRemaining = settings.triggerRemaining.toInt().coerceIn(
                MIN_ENDLESS_TRIGGER_REMAINING,
                MAX_ENDLESS_TRIGGER_REMAINING,
            )
            SoulbeetMediaRepository.shared.updateEndlessSettings(
                enabled = settings.enabled,
                feel = feelKey,
                batchSize = batchSize,
                triggerRemaining = triggerRemaining,
                includeDiscovery = settings.includeDiscovery,
            )
            runCatching {
                prefsStore.saveEndlessSettings(
                    enabled = settings.enabled,
                    feel = feelKey,
                    batchSize = batchSize,
                    triggerRemaining = triggerRemaining,
                    includeDiscovery = settings.includeDiscovery,
                )
            }
        }
    }

    private fun persistCurrentEndlessSettingsToCore() {
        val st = SoulbeetMediaRepository.shared.playbackState.value
        val snapshot = FfiEndlessSettings(
            enabled = st.endlessEnabled,
            feel = parseEndlessFeel(st.endlessFeel),
            batchSize = st.endlessBatchSize.coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE).toUInt(),
            triggerRemaining = st.endlessTriggerRemaining.coerceIn(
                MIN_ENDLESS_TRIGGER_REMAINING,
                MAX_ENDLESS_TRIGGER_REMAINING,
            ).toUInt(),
            includeDiscovery = st.endlessIncludeDiscovery,
        )
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            runCatching { core.updateEndlessSettings(snapshot) }
        }
    }

    fun setEndlessEnabled(enabled: Boolean) {
        if (_uiState.value.isRemoteControlling) {
            _uiState.update { it.copy(optimisticRemoteEndless = enabled) }
            sendRemoteCommand(FfiConnectCommand.SetEndless(enabled = enabled))
            return
        }
        SoulbeetMediaRepository.shared.updateEndlessEnabled(enabled)
        mediaBridge.setEndlessEnabled(enabled)
        viewModelScope.launch {
            prefsStore.setEndlessEnabled(enabled)
        }
        if (!mediaBridge.isConnected.value) {
            persistCurrentEndlessSettingsToCore()
        }
    }

    fun setEndlessEnabledInSettings(enabled: Boolean) {
        SoulbeetMediaRepository.shared.updateEndlessEnabled(enabled)
        mediaBridge.setEndlessEnabled(enabled)
        viewModelScope.launch {
            prefsStore.setEndlessEnabled(enabled)
        }
        if (!mediaBridge.isConnected.value) {
            persistCurrentEndlessSettingsToCore()
        }
    }

    fun setEndlessFeel(feelKey: String) {
        val normalized = normalizeEndlessFeelKey(feelKey)
        SoulbeetMediaRepository.shared.updateEndlessFeel(normalized)
        mediaBridge.setEndlessFeel(normalized)
        viewModelScope.launch {
            prefsStore.setEndlessFeel(normalized)
        }
        if (!mediaBridge.isConnected.value) {
            persistCurrentEndlessSettingsToCore()
        }
    }

    fun refreshEndlessQueue() {
        if (_uiState.value.isRemoteControlling) return
        mediaBridge.refreshEndless()
    }

    fun promoteEndlessItem(index: Int) {
        if (_uiState.value.isRemoteControlling) return
        mediaBridge.promoteEndlessItem(index)
    }

    fun setEndlessBatchSize(batchSize: Int) {
        val clamped = batchSize.coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
        val cur = SoulbeetMediaRepository.shared.playbackState.value
        SoulbeetMediaRepository.shared.updateEndlessSettings(
            enabled = cur.endlessEnabled,
            feel = cur.endlessFeel,
            batchSize = clamped,
            triggerRemaining = cur.endlessTriggerRemaining,
            includeDiscovery = cur.endlessIncludeDiscovery,
        )
        viewModelScope.launch {
            prefsStore.setEndlessBatchSize(clamped)
        }
        persistCurrentEndlessSettingsToCore()
    }

    fun setEndlessTriggerRemaining(triggerRemaining: Int) {
        val clamped = triggerRemaining.coerceIn(MIN_ENDLESS_TRIGGER_REMAINING, MAX_ENDLESS_TRIGGER_REMAINING)
        val cur = SoulbeetMediaRepository.shared.playbackState.value
        SoulbeetMediaRepository.shared.updateEndlessSettings(
            enabled = cur.endlessEnabled,
            feel = cur.endlessFeel,
            batchSize = cur.endlessBatchSize,
            triggerRemaining = clamped,
            includeDiscovery = cur.endlessIncludeDiscovery,
        )
        viewModelScope.launch {
            prefsStore.setEndlessTriggerRemaining(clamped)
        }
        persistCurrentEndlessSettingsToCore()
    }

    fun setEndlessIncludeDiscovery(includeDiscovery: Boolean) {
        val cur = SoulbeetMediaRepository.shared.playbackState.value
        SoulbeetMediaRepository.shared.updateEndlessSettings(
            enabled = cur.endlessEnabled,
            feel = cur.endlessFeel,
            batchSize = cur.endlessBatchSize,
            triggerRemaining = cur.endlessTriggerRemaining,
            includeDiscovery = includeDiscovery,
        )
        viewModelScope.launch {
            prefsStore.setEndlessIncludeDiscovery(includeDiscovery)
        }
        persistCurrentEndlessSettingsToCore()
    }

    fun setCacheMaxAudioBytes(maxBytes: Long) {
        if (maxBytes <= 0L) return
        viewModelScope.launch {
            prefsStore.setCacheMaxAudioBytes(maxBytes)
            val core = SoulbeetCoreProvider.getOrNull()
            if (core != null) {
                withContext(Dispatchers.IO) {
                    cachePolicyMutex.withLock {
                        val currentPolicy = runCatching { core.cachePolicy() }.getOrNull()
                            ?: return@withLock
                        runCatching {
                            core.setCachePolicy(currentPolicy.copy(maxBytes = maxBytes.toULong()))
                        }
                    }
                }
                refreshLibrarySnapshot(refreshTracks = false)
            }
            showNotice("Offline cache limit set to ${FormattingUtils.formatBytes(maxBytes)}")
        }
    }

    fun clearUnpinnedCache() {
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            var clearFailed = false
            val clearedBytes = withContext(Dispatchers.IO) {
                cachePolicyMutex.withLock {
                    val before = runCatching { core.cacheStats().unpinnedAudioBytes.toLong() }
                        .getOrDefault(0L)
                    if (before <= 0L) return@withLock 0L
                    val prevPolicy = runCatching { core.cachePolicy() }.getOrNull()
                        ?: return@withLock 0L
                    val purgeResult = try {
                        runCatching { core.setCachePolicy(prevPolicy.copy(maxBytes = 0uL)) }
                    } finally {
                        runCatching { core.setCachePolicy(prevPolicy) }
                    }
                    if (purgeResult.isFailure) {
                        clearFailed = true
                        return@withLock 0L
                    }
                    val after = runCatching { core.cacheStats().unpinnedAudioBytes.toLong() }
                        .getOrDefault(0L)
                    (before - after).coerceAtLeast(0L)
                }
            }
            refreshLibrarySnapshot(refreshTracks = false)
            when {
                clearFailed -> showNotice("Failed to clear unpinned cache")
                clearedBytes > 0L ->
                    showNotice("Cleared ${FormattingUtils.formatBytes(clearedBytes)} of unpinned cache")
                else -> showNotice("No unpinned cache to clear")
            }
        }
    }

    fun setShowSettingsSheet(show: Boolean) {
        val core = SoulbeetCoreProvider.getOrNull()
        _uiState.update { state ->
            val willLoadAcceptShares = show &&
                state.config.isConfigured &&
                !state.config.offlineOnly &&
                !state.acceptSharesSaving &&
                core != null &&
                !core.isOfflineOnly()
            state.copy(
                showSettingsSheet = show,
                showChangePasswordDialog = if (show) state.showChangePasswordDialog else false,
                passwordChangeError = if (show) state.passwordChangeError else null,
                acceptSharesLoading = if (willLoadAcceptShares) true else state.acceptSharesLoading,
                acceptSharesError = if (willLoadAcceptShares) null else state.acceptSharesError,
            )
        }
        if (show) {
            viewModelScope.launch { refreshOutboxAndCacheStats() }
            if (core != null) {
                refreshEndlessSettingsFromCore(core)
            }
            loadAcceptShares()
        }
    }

    // =========================================================================
    // Server Transfers, Match Picker & In-App Password Change
    // =========================================================================

    fun setShowTransfersSheet(show: Boolean) {
        val cfg = _uiState.value.config
        val onlineConfigured = cfg.isConfigured && !cfg.offlineOnly
        val willCheckDial = show && onlineConfigured && _uiState.value.transferSnapshot?.connected != true
        _uiState.update {
            it.copy(
                showTransfersSheet = show,
                matchPickerState = if (show) it.matchPickerState else null,
                isConnectingTransfersWs = if (willCheckDial) true else it.isConnectingTransfersWs,
            )
        }
        if (show) {
            viewModelScope.launch {
                var handedOffDial = false
                try {
                    val core = SoulbeetCoreProvider.getOrNull()
                    if (core == null || core.isOfflineOnly() || _uiState.value.config.offlineOnly || !_uiState.value.config.isConfigured) {
                        _uiState.update { it.copy(isConnectingTransfersWs = false) }
                        return@launch
                    }
                    val snap = withContext(Dispatchers.IO) {
                        runCatching { core.transferSnapshot() }.getOrNull()
                    }
                    val needDial = snap == null || !snap.connected
                    connectController.updateCachedTransferSnapshot(snap)
                    _uiState.update {
                        it.copy(
                            transferSnapshot = snap ?: it.transferSnapshot,
                            isConnectingTransfersWs = if (needDial) {
                                true
                            } else {
                                connectController.isTransfersDialActive()
                            },
                        )
                    }
                    if (needDial) {
                        handedOffDial = true
                        launchTransfersWsDial(core, force = false)
                    }
                } finally {
                    if (willCheckDial && !handedOffDial && !connectController.isTransfersDialActive()) {
                        connectController.setConnectingTransfersWs(false)
                        _uiState.update { it.copy(isConnectingTransfersWs = false) }
                    }
                }
            }
        }
    }

    fun reconnectTransfers() {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured) {
            _uiState.update { it.copy(isConnectingTransfersWs = false) }
            return
        }
        if (cfg.offlineOnly) {
            _uiState.update { it.copy(isConnectingTransfersWs = false) }
            showNotice("Disable Offline Only to reconnect")
            return
        }
        val core = SoulbeetCoreProvider.getOrNull()
        if (core == null || core.isOfflineOnly()) {
            _uiState.update { it.copy(isConnectingTransfersWs = false) }
            return
        }
        launchTransfersWsDial(core, force = true, notifyOnFailure = true)
    }

    fun loadMatchChoices(groupId: String, itemKey: String) {
        _uiState.update {
            it.copy(
                matchPickerState = MatchPickerUiState(
                    groupId = groupId,
                    itemKey = itemKey,
                    loading = true,
                ),
            )
        }
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                _uiState.update {
                    it.copy(
                        matchPickerState = it.matchPickerState?.copy(
                            loading = false,
                            error = "Server connection is not ready.",
                        ),
                    )
                }
                return@launch
            }
            val result = withContext(Dispatchers.IO) {
                runCatching { core.fetchImportChoices(itemKey) }
            }
            result.fold(
                onSuccess = { choices ->
                    _uiState.update { st ->
                        if (st.matchPickerState?.itemKey != itemKey) st
                        else st.copy(
                            matchPickerState = st.matchPickerState.copy(
                                loading = false,
                                choices = choices,
                                error = null,
                            ),
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update { st ->
                        if (st.matchPickerState?.itemKey != itemKey) st
                        else st.copy(
                            matchPickerState = st.matchPickerState.copy(
                                loading = false,
                                error = err.localizedMessage ?: "Failed to load matches",
                            ),
                        )
                    }
                },
            )
        }
    }

    fun closeMatchPicker() {
        _uiState.update { it.copy(matchPickerState = null) }
    }

    fun resolveImportChoice(itemKey: String, choice: FfiImportChoice) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        _uiState.update {
            it.copy(matchPickerState = it.matchPickerState?.copy(submitting = true))
        }
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { core.resolveImportChoice(itemKey, choice) }
            }
            res.fold(
                onSuccess = {
                    _uiState.update { it.copy(matchPickerState = null) }
                    showNotice("Applying match and importing...")
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            matchPickerState = it.matchPickerState?.copy(
                                submitting = false,
                                error = err.localizedMessage ?: "Could not apply match",
                            ),
                        )
                    }
                    showNotice(err.localizedMessage ?: "Could not apply match", isError = true)
                },
            )
        }
    }

    fun cancelTransfer(id: String, source: String, backend: String?) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { core.cancelDownload(id = id, source = source, backend = backend) }
            }
            res.fold(
                onSuccess = { showNotice("Transfer cancelled") },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Could not cancel transfer", isError = true)
                },
            )
        }
    }

    fun discardTransfers(items: List<String>) {
        if (items.isEmpty()) return
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { core.discardTransfers(items) }
            }
            res.fold(
                onSuccess = {
                    _uiState.update { it.copy(matchPickerState = null) }
                    showNotice("Transfers cleared")
                },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Could not discard transfers", isError = true)
                },
            )
        }
    }

    fun openChangePasswordDialog() {
        _uiState.update {
            it.copy(
                showChangePasswordDialog = true,
                passwordChangeInFlight = false,
                passwordChangeError = null,
            )
        }
    }

    fun dismissChangePasswordDialog() {
        _uiState.update {
            it.copy(
                showChangePasswordDialog = false,
                passwordChangeInFlight = false,
                passwordChangeError = null,
            )
        }
    }

    fun submitChangePassword(currentPassword: String, newPassword: String) {
        val core = SoulbeetCoreProvider.getOrNull()
        if (core == null) {
            _uiState.update { it.copy(passwordChangeError = "Not connected to a Soulbeet server.") }
            return
        }
        _uiState.update { it.copy(passwordChangeInFlight = true, passwordChangeError = null) }
        viewModelScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching { core.changePassword(currentPassword, newPassword) }
            }
            res.fold(
                onSuccess = { renewedToken ->
                    if (!renewedToken.isNullOrBlank()) {
                        val cfg = _uiState.value.config
                        val saveRes = withContext(Dispatchers.IO) {
                            runCatching {
                                prefsStore.saveSession(
                                    serverUrl = cfg.serverUrl,
                                    authKind = StoredAuthKind.COOKIE,
                                    authToken = renewedToken,
                                    username = cfg.username,
                                    navidrome = cfg.navidrome,
                                )
                            }
                        }
                        if (saveRes.isFailure) {
                            val saveErr = saveRes.exceptionOrNull()
                            _uiState.update {
                                it.copy(
                                    passwordChangeInFlight = false,
                                    passwordChangeError = "Password updated on server, but saving the renewed session securely failed: ${saveErr?.localizedMessage ?: "Keystore error"}. Please sign in again.",
                                )
                            }
                            return@fold
                        }
                        val updatedCfg = cfg.copy(
                            authKind = StoredAuthKind.COOKIE,
                            authToken = renewedToken,
                        )
                        connectWsIfOnline(core, updatedCfg, force = true)
                    }
                    _uiState.update {
                        it.copy(
                            showChangePasswordDialog = false,
                            passwordChangeInFlight = false,
                            passwordChangeError = null,
                        )
                    }
                    showNotice("Password updated")
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            passwordChangeInFlight = false,
                            passwordChangeError = err.localizedMessage ?: "Could not update password",
                        )
                    }
                },
            )
        }
    }

    // =========================================================================
    // Track & Album Sharing, Share History & Accept Incoming Shares
    // =========================================================================

    fun openShareTrack(track: FfiTrack) = shareController.openShareTrack(track)

    fun openShareAlbum(detail: ContainerDetailUi) = shareController.openShareAlbum(detail)

    fun closeShareSheet() = shareController.closeShareSheet()

    fun retryLoadShareRecipients() = shareController.retryLoadShareRecipients()

    fun toggleShareRecipient(userId: String) = shareController.toggleShareRecipient(userId)

    fun selectAllShareRecipients() = shareController.selectAllShareRecipients()

    fun clearShareRecipients() = shareController.clearShareRecipients()

    fun submitShare() = shareController.submitShare()

    fun openShareHistory() = shareController.openShareHistory()

    fun closeShareHistory() = shareController.closeShareHistory()

    fun setShareHistoryDirection(direction: FfiShareDirection) =
        shareController.setShareHistoryDirection(direction)

    fun refreshShareHistory() = shareController.refreshShareHistory()

    fun loadAcceptShares() = shareController.loadAcceptShares()

    fun setAcceptShares(enabled: Boolean) = shareController.setAcceptShares(enabled)

    fun setShowNowPlayingSheet(show: Boolean) {
        _uiState.update {
            it.copy(
                showNowPlayingSheet = show,
                showLyricsPanel = if (!show) false else it.showLyricsPanel,
            )
        }
    }

    fun setShowLyricsPanel(show: Boolean) {
        if (!show) {
            _uiState.update { it.copy(showLyricsPanel = false) }
            return
        }
        var shouldFetch = false
        _uiState.update { state ->
            val needFetch = state.lyricsData == null &&
                !state.isFetchingLyrics &&
                state.effectivePlayback.currentTrackId != null
            val canFetchOnline = state.config.isConfigured && !state.config.offlineOnly
            shouldFetch = needFetch
            state.copy(
                showLyricsPanel = true,
                isFetchingLyrics = if (needFetch && canFetchOnline) true else state.isFetchingLyrics,
                lyricsError = when {
                    needFetch && !canFetchOnline -> "Go online to fetch synced lyrics"
                    needFetch -> null
                    else -> state.lyricsError
                },
            )
        }
        if (shouldFetch) {
            fetchCurrentTrackLyrics()
        }
    }

    fun setShowQueueSheet(show: Boolean) {
        _uiState.update { it.copy(showQueueSheet = show) }
    }

    fun setShowConnectSheet(show: Boolean) {
        _uiState.update { it.copy(showConnectSheet = show) }
        if (show) {
            reconnectConnect(force = false)
        }
    }

    fun onAppForegrounded() {
        reconnectConnect(force = false)
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        val nowMs = System.currentTimeMillis()
        val curHour = LocalTime.now().hour
        val curWeekday = SoulbeetApiClient.currentIsoWeekday()
        val curDateKey = java.time.LocalDate.now().toString()
        val inMemoryValidUntil = mixesValidUntilUnixMs
        val clockRolled = (mixesLastLocalHour != null && mixesLastLocalHour != curHour) ||
            (mixesLastLocalWeekday != null && mixesLastLocalWeekday != curWeekday) ||
            (mixesLastDateKey != null && mixesLastDateKey != curDateKey)
        if (inMemoryValidUntil != null) {
            val mixesExpired = nowMs >= inMemoryValidUntil
            if (mixesExpired || clockRolled) {
                scheduleMixesDomainRefresh(alsoSyncCore = true)
            } else {
                scheduleMixesBoundaryTimer(inMemoryValidUntil)
            }
            return
        }
        if (clockRolled) {
            scheduleMixesDomainRefresh(alsoSyncCore = true)
            return
        }
        val mySessionGen = sessionGen.get()
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val persistedValidUntil = withContext(Dispatchers.IO) {
                runCatching { core.getMixesValidUntilUnixMs() }.getOrNull()
            }
            if (sessionGen.get() != mySessionGen) return@launch
            val latestCfg = _uiState.value.config
            if (!latestCfg.isConfigured || latestCfg.offlineOnly) return@launch
            if (mixesValidUntilUnixMs == null && persistedValidUntil != null) {
                mixesValidUntilUnixMs = persistedValidUntil
            }
            val effectiveValidUntil = mixesValidUntilUnixMs ?: persistedValidUntil
            if (effectiveValidUntil != null && System.currentTimeMillis() >= effectiveValidUntil) {
                scheduleMixesDomainRefresh(alsoSyncCore = true)
            } else {
                scheduleMixesBoundaryTimer(effectiveValidUntil)
            }
        }
    }

    fun reconnectConnect(force: Boolean = false) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured) {
            _uiState.update { it.copy(isConnectingConnectWs = false) }
            return
        }
        if (cfg.offlineOnly) {
            _uiState.update { it.copy(isConnectingConnectWs = false) }
            if (force) showNotice("Disable Offline Only to reconnect")
            return
        }
        val willCheckConnect = force || _uiState.value.connectState?.connected != true
        if (willCheckConnect) {
            _uiState.update { it.copy(isConnectingConnectWs = true) }
        }
        viewModelScope.launch {
            var handedOffConnectDial = false
            try {
                val core = SoulbeetCoreProvider.getOrNull()
                if (core == null || core.isOfflineOnly() || _uiState.value.config.offlineOnly || !_uiState.value.config.isConfigured) {
                    _uiState.update {
                        it.copy(
                            isConnectingConnectWs = false,
                            isConnectingTransfersWs = false,
                        )
                    }
                    return@launch
                }
                val liveState = withContext(Dispatchers.IO) {
                    runCatching { core.connectState() }.getOrNull()
                }
                val liveTransfers = withContext(Dispatchers.IO) {
                    runCatching { core.transferSnapshot() }.getOrNull()
                }
                val needConnectDial = force || liveState?.connected != true
                val needTransfersDial = force || liveTransfers?.connected != true
                if (liveState != null) {
                    connectController.updateCachedConnectState(liveState)
                }
                if (liveTransfers != null) {
                    connectController.updateCachedTransferSnapshot(liveTransfers)
                }
                _uiState.update {
                    it.copy(
                        connectState = liveState ?: it.connectState,
                        transferSnapshot = liveTransfers ?: it.transferSnapshot,
                        isConnectingConnectWs = if (needConnectDial) {
                            true
                        } else {
                            connectController.isConnectDialActive()
                        },
                        isConnectingTransfersWs = if (needTransfersDial) {
                            true
                        } else {
                            connectController.isTransfersDialActive()
                        },
                    )
                }
                if (needConnectDial) {
                    handedOffConnectDial = true
                    launchConnectWsDial(core, force = force)
                }
                if (needTransfersDial) {
                    launchTransfersWsDial(core, force = force)
                }
            } finally {
                if (willCheckConnect && !handedOffConnectDial && !connectController.isConnectDialActive()) {
                    connectController.setConnectingConnectWs(false)
                    _uiState.update { it.copy(isConnectingConnectWs = false) }
                }
            }
        }
    }

    fun setShowCultureEditor(show: Boolean) {
        _uiState.update { it.copy(showCultureEditor = show) }
        if (show && _uiState.value.cultureProfile == null && !_uiState.value.config.offlineOnly) {
            retryCultureProfile()
        }
    }

    fun setShowAllMomentsSheet(show: Boolean) {
        if (!show) {
            clearInlineMixPreview()
        }
        _uiState.update {
            it.copy(
                showAllMomentsSheet = show,
                showTimeCapsulesSheet = if (show) false else it.showTimeCapsulesSheet,
            )
        }
    }

    fun setShowTimeCapsulesSheet(show: Boolean) {
        if (!show) {
            clearInlineMixPreview()
        }
        _uiState.update {
            it.copy(
                showTimeCapsulesSheet = show,
                showAllMomentsSheet = if (show) false else it.showAllMomentsSheet,
            )
        }
    }

    fun refreshDiscoverNow() {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured) return
        if (cfg.offlineOnly) {
            showNotice("Disable Offline Only to refresh Discover")
            return
        }
        discoverRefreshJob?.cancel()
        val gen = discoverRefreshGen.incrementAndGet()
        _uiState.update { it.copy(isRefreshingDiscovery = true) }
        refreshRemoteDiscoveryData()
        val metaJob = discoveryMetaJob
        discoverRefreshJob = viewModelScope.launch {
            try {
                val core = SoulbeetCoreProvider.getOrNull()
                if (core != null) {
                    pushWeatherCoordinatesToCore(core, cfg)
                    withContext(Dispatchers.IO) {
                        runCatching {
                            core.drainOutbox()
                            core.syncNow(forceFull = false)
                        }
                    }
                    if (discoverRefreshGen.get() == gen) {
                        refreshLibrarySnapshot()
                    }
                }
                metaJob?.join()
            } finally {
                if (discoverRefreshGen.get() == gen) {
                    _uiState.update { it.copy(isRefreshingDiscovery = false) }
                }
            }
        }
    }

    fun triggerManualSync(forceFull: Boolean = false) {
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            if (core.isOfflineOnly()) {
                showNotice("Disable Offline Only to sync")
                return@launch
            }
            _uiState.update { it.copy(isSyncing = true) }
            pushWeatherCoordinatesToCore(core, _uiState.value.config)
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    core.drainOutbox()
                    core.syncNow(forceFull = forceFull)
                }
            }
            _uiState.update { it.copy(isSyncing = false) }
            result.fold(
                onSuccess = { report ->
                    refreshLibrarySnapshot()
                    refreshRemoteDiscoveryData()
                    warmCoverArtInBackground(core)
                    showNotice("Synced ${report.tracksSynced} tracks · ${report.playlistsSynced} playlists")
                },
                onFailure = { err ->
                    showNotice("Sync error: ${err.localizedMessage ?: "unreachable"}", isError = true)
                },
            )
        }
    }

    fun drainOutboxNow() {
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val report = withContext(Dispatchers.IO) {
                runCatching {
                    core.retryDeadLetters()
                    core.drainOutbox()
                }.getOrNull()
            }
            refreshOutboxAndCacheStats()
            if (report != null) {
                showNotice("Replayed ${report.replayed} queued changes (${report.remaining} remaining)")
            }
        }
    }

    // =========================================================================
    // Playback Controls & Contextual Mix Resolution
    // =========================================================================

    @Volatile
    private var pendingOriginDispatch: PendingOriginDispatch? = null

    private fun recordPlaybackDispatch(
        origin: PlaybackOrigin,
        expectedSourceLabel: String? = null,
        expectedQueueIds: List<String>? = null,
        commitImmediately: Boolean = true,
    ) {
        pendingOriginDispatch = PendingOriginDispatch(
            origin = origin,
            expectedSourceLabel = expectedSourceLabel?.trim()?.takeIf { it.isNotEmpty() },
            expectedQueueIds = expectedQueueIds,
            commitOnTransitionOnly = !commitImmediately,
        )
        if (commitImmediately) {
            _uiState.update { it.copy(playbackOrigin = origin) }
        }
    }

    fun playTrack(track: FfiTrack, sourceLabel: String? = null) {
        if (sendRemoteLoadQueue(songIds = listOf(track.id), startIndex = 0)) {
            return
        }
        val offlineIds = _uiState.value.offlineTrackIds
        if (_uiState.value.config.offlineOnly && !offlineIds.contains(track.id)) {
            showNotice("Not cached offline")
            return
        }
        recordPlaybackDispatch(
            origin = PlaybackOrigin.NonMix,
            expectedSourceLabel = sourceLabel,
            expectedQueueIds = listOf(track.id),
            commitImmediately = true,
        )
        mediaBridge.playTrack(
            track = track,
            isOfflineCached = offlineIds.contains(track.id),
            sourceLabel = sourceLabel,
        )
    }

    fun playQueue(
        tracks: List<FfiTrack>,
        startIndex: Int = 0,
        sourceLabel: String? = null,
        origin: PlaybackOrigin = PlaybackOrigin.NonMix,
        shuffle: Boolean? = null,
        isAlbumContext: Boolean = false,
    ) {
        if (tracks.isEmpty()) return
        if (_uiState.value.isRemoteControlling && sendRemoteLoadQueue(
                songIds = tracks.map { it.id },
                startIndex = startIndex.coerceIn(0, tracks.lastIndex),
                shuffle = shuffle,
            )
        ) {
            return
        }
        val offlineIds = _uiState.value.offlineTrackIds
        val playable = if (_uiState.value.config.offlineOnly) {
            tracks.filter { offlineIds.contains(it.id) }
        } else {
            tracks
        }
        if (playable.isEmpty()) {
            showNotice("No offline-cached tracks in this list")
            return
        }
        val targetTrack = tracks.getOrNull(startIndex)
        val matchedIndex = if (targetTrack != null) {
            playable.indexOfFirst { it.id == targetTrack.id }
        } else {
            -1
        }
        val adjustedStart = when {
            matchedIndex >= 0 -> matchedIndex
            shuffle == true -> playable.indices.random()
            else -> 0
        }
        val normalizedOrigin = when (origin) {
            is PlaybackOrigin.Mix -> origin.copy(
                slug = normalizeMixSlug(origin.slug),
                playlistId = origin.playlistId?.trim()?.takeIf { it.isNotEmpty() },
            )
            is PlaybackOrigin.Playlist -> origin.copy(
                playlistId = origin.playlistId.trim(),
                sleeveSlug = origin.sleeveSlug?.trim()?.takeIf { it.isNotEmpty() }?.let(::normalizeMixSlug),
            )
            else -> origin
        }
        recordPlaybackDispatch(
            origin = normalizedOrigin,
            expectedSourceLabel = sourceLabel,
            expectedQueueIds = playable.map { it.id },
            commitImmediately = true,
        )
        mediaBridge.playQueue(
            tracks = playable,
            startIndex = adjustedStart,
            offlineIds = offlineIds,
            sourceLabel = sourceLabel,
            shuffle = shuffle,
            isAlbumContext = isAlbumContext,
        )
    }

    /**
     * Enqueues the full pending discovery triage deck starting at [card], or toggles play/pause
     * if [card] is already active inside the Discovery Triage queue so playback resumes in place.
     */
    fun playTriageFrom(card: TriageCardItem) {
        val selected = card.track ?: run {
            showNotice("Track is not indexed in Navidrome yet.")
            return
        }
        val currentState = _uiState.value
        val allDeck = currentState.triageDeck.mapNotNull { it.track }
        if (currentState.isRemoteControlling) {
            if (currentState.effectivePlayback.currentTrackId == selected.id) {
                togglePlayPause()
                return
            }
            val startIndex = allDeck.indexOfFirst { it.id == selected.id }
            if (startIndex >= 0) {
                playQueue(tracks = allDeck, startIndex = startIndex, sourceLabel = "Discovery Triage")
            } else {
                playTrack(selected, sourceLabel = "Discovery Triage")
            }
            return
        }
        val offlineIds = currentState.offlineTrackIds
        val playableDeck = if (currentState.config.offlineOnly) {
            allDeck.filter { offlineIds.contains(it.id) }
        } else {
            allDeck
        }
        if (currentState.playback.currentTrackId == selected.id) {
            if (currentState.playback.isPlaying) {
                mediaBridge.togglePlayPause()
                return
            }
            if (currentState.playback.sourceLabel == "Discovery Triage" &&
                (currentState.queueTracks.size > 1 || playableDeck.size <= 1)
            ) {
                mediaBridge.togglePlayPause()
                return
            }
        }
        if (playableDeck.isEmpty()) {
            if (currentState.config.offlineOnly) {
                showNotice("No offline-cached tracks in this list")
            } else {
                playTrack(selected, sourceLabel = "Discovery Triage")
            }
            return
        }
        val startIndex = playableDeck.indexOfFirst { it.id == selected.id }
        if (startIndex < 0) {
            playTrack(selected, sourceLabel = "Discovery Triage")
            return
        }
        playQueue(
            tracks = playableDeck,
            startIndex = startIndex,
            sourceLabel = "Discovery Triage",
        )
    }

    fun playContainer(
        mediaId: String,
        title: String? = null,
        originOverride: PlaybackOrigin? = null,
    ) {
        val targetId = _controlledDeviceId.value
        if (targetId != null && _uiState.value.isRemoteControlling) {
            viewModelScope.launch {
                val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
                val songIds = withContext(Dispatchers.IO) {
                    when {
                        mediaId.startsWith(AutoBrowseTree.PREFIX_PLAYLIST) -> {
                            val id = mediaId.removePrefix(AutoBrowseTree.PREFIX_PLAYLIST)
                            runCatching { core.listTracksByPlaylist(id).map { it.id } }
                                .getOrDefault(emptyList())
                        }
                        mediaId.startsWith(AutoBrowseTree.PREFIX_ALBUM) -> {
                            val id = mediaId.removePrefix(AutoBrowseTree.PREFIX_ALBUM)
                            runCatching { core.listTracksByAlbum(id).map { it.id } }
                                .getOrDefault(emptyList())
                        }
                        mediaId.startsWith(AutoBrowseTree.PREFIX_TRACK) -> {
                            val id = mediaId.removePrefix(AutoBrowseTree.PREFIX_TRACK)
                            listOfNotNull(id.takeIf { it.isNotBlank() })
                        }
                        else -> emptyList()
                    }
                }
                if (songIds.isNotEmpty()) {
                    sendRemoteLoadQueue(songIds = songIds, startIndex = 0, targetOverride = targetId)
                } else {
                    showNotice("No tracks available for ${title ?: "this item"}")
                }
            }
            return
        }
        if (originOverride != null) {
            recordPlaybackDispatch(
                origin = originOverride,
                expectedSourceLabel = title,
                commitImmediately = false,
            )
        } else if (mediaId.startsWith(AutoBrowseTree.PREFIX_PLAYLIST)) {
            val plId = mediaId.removePrefix(AutoBrowseTree.PREFIX_PLAYLIST)
            val snapshot = _uiState.value
            val matchedMix = snapshot.contextualMixes.firstOrNull { it.navidromePlaylistId == plId }
            val matchedPl = snapshot.playlists.firstOrNull { it.id == plId }
            val origin: PlaybackOrigin = if (matchedMix != null) {
                PlaybackOrigin.Mix(slug = normalizeMixSlug(matchedMix.slug), playlistId = plId)
            } else {
                val resolvedSlug = matchedPl?.let { resolvePlaylistSleeveSlug(it.name, it.slug, it.kind) }
                    ?: title?.let { resolvePlaylistSleeveSlug(it) }
                PlaybackOrigin.Playlist(playlistId = plId, sleeveSlug = resolvedSlug)
            }
            // Commit only once the media service transitions playback, so failed/empty containers
            // never leave a false active sleeve while previous audio continues playing.
            recordPlaybackDispatch(
                origin = origin,
                expectedSourceLabel = title ?: matchedMix?.title ?: matchedPl?.name,
                commitImmediately = false,
            )
        } else {
            recordPlaybackDispatch(
                origin = PlaybackOrigin.NonMix,
                expectedSourceLabel = title,
                commitImmediately = false,
            )
        }
        mediaBridge.playContainer(mediaId, title)
    }

    /**
     * Plays a contextual or seasonal mix: uses its synced Navidrome playlist when available,
     * otherwise fetches the materialized mix playlist via `/api/discovery/contextual-mixes/playlist`
     * so Moment Mixes (`Drive`, `Morning`, `Focus`, `Late Night`) never fall back to `for_you:triage`.
     */
    fun playContextualMix(mix: ContextualMixUi) {
        val syncedId = mix.navidromePlaylistId
        if (!syncedId.isNullOrBlank()) {
            playContainer(
                mediaId = "${AutoBrowseTree.PREFIX_PLAYLIST}$syncedId",
                title = mix.title,
                originOverride = PlaybackOrigin.Mix(
                    slug = normalizeMixSlug(mix.slug),
                    playlistId = syncedId,
                ),
            )
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            // Offline fallback: look for a local playlist matching the slug or title
            val localMatch = _uiState.value.playlists.firstOrNull { pl ->
                pl.slug.equals(mix.slug, ignoreCase = true) || pl.name.equals(mix.title, ignoreCase = true)
            }
            if (localMatch != null) {
                playContainer(
                    mediaId = "${AutoBrowseTree.PREFIX_PLAYLIST}${localMatch.id}",
                    title = mix.title,
                    originOverride = PlaybackOrigin.Mix(
                        slug = normalizeMixSlug(mix.slug),
                        playlistId = localMatch.id,
                    ),
                )
            } else {
                showNotice("Go online or pin ${mix.title} to play offline")
            }
            return
        }

        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            apiClient.fetchContextualMixPlaylist(cfg, mix.slug).fold(
                onSuccess = { mixTracks ->
                    if (mixTracks.isEmpty()) {
                        showNotice("${mix.title} has no playable tracks yet")
                        return@fold
                    }
                    val ids = mixTracks.map { it.songId }
                    val localById = withContext(Dispatchers.IO) {
                        runCatching { core.getTracksByIds(ids) }
                            .getOrDefault(emptyList())
                            .associateBy { it.id }
                    }
                    val resolved = mixTracks.map { mt ->
                        localById[mt.songId]?.let { local ->
                            if (!mt.owned && !local.isDiscovery && !local.starred) {
                                local.copy(isDiscovery = true)
                            } else {
                                local
                            }
                        } ?: FfiTrack(
                            id = mt.songId,
                            title = mt.title,
                            artistId = null,
                            artistName = mt.artist,
                            albumId = null,
                            albumName = mt.album.orEmpty(),
                            trackNumber = null,
                            discNumber = null,
                            durationSecs = mt.durationSecs ?: 0L,
                            year = null,
                            genre = null,
                            bitRate = null,
                            suffix = null,
                            contentType = null,
                            sizeBytes = null,
                            coverArtId = mt.songId.takeIf { it.isNotBlank() },
                            path = null,
                            starred = mt.starred,
                            userRating = mt.rating.toLong(),
                            playCount = 0L,
                            lastPlayedAt = null,
                            musicbrainzId = null,
                            isDiscovery = !mt.owned,
                            rgTrackGain = null,
                            rgAlbumGain = null,
                            rgTrackPeak = null,
                            rgAlbumPeak = null,
                            updatedAt = 0L,
                        )
                    }
                    playQueue(
                        tracks = resolved,
                        startIndex = 0,
                        sourceLabel = mix.title,
                        origin = PlaybackOrigin.Mix(
                            slug = mix.slug,
                            playlistId = mix.navidromePlaylistId,
                        ),
                    )
                },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Failed to load ${mix.title}", isError = true)
                },
            )
        }
    }

    fun togglePlayPause() {
        if (sendRemoteCommand(FfiConnectCommand.TogglePlay)) return
        mediaBridge.togglePlayPause()
    }

    fun skipNext() {
        if (sendRemoteCommand(FfiConnectCommand.Next)) return
        mediaBridge.skipNext()
    }

    fun skipPrevious() {
        if (sendRemoteCommand(FfiConnectCommand.Previous)) return
        mediaBridge.skipPrevious()
    }

    fun seekTo(positionMs: Long) {
        val clamped = positionMs.coerceAtLeast(0L)
        if (_uiState.value.isRemoteControlling) {
            optimisticRemoteSeek = clamped to System.currentTimeMillis()
            _effectivePlaybackPositionMs.value = clamped
            sendRemoteCommand(FfiConnectCommand.Seek(clamped.toULong()))
            return
        }
        mediaBridge.seekTo(clamped)
    }

    fun playQueueIndex(index: Int) {
        val safeIdx = index.coerceAtLeast(0)
        val remoteSnap = _uiState.value.controlledSnapshot
        val targetIdx = if (_uiState.value.isRemoteControlling && remoteSnap != null) {
            remoteQueueIndexForRow(remoteSnap, safeIdx)
        } else {
            safeIdx.toUInt()
        }
        if (sendRemoteCommand(FfiConnectCommand.JumpToQueueIndex(targetIdx))) return
        mediaBridge.playQueueIndex(safeIdx)
    }

    fun removeQueueItemAt(index: Int) {
        val safeIdx = index.coerceAtLeast(0)
        val remoteSnap = _uiState.value.controlledSnapshot
        val targetIdx = if (_uiState.value.isRemoteControlling && remoteSnap != null) {
            remoteQueueIndexForRow(remoteSnap, safeIdx)
        } else {
            safeIdx.toUInt()
        }
        if (sendRemoteCommand(FfiConnectCommand.RemoveFromQueue(targetIdx))) return
        mediaBridge.removeQueueItemAt(safeIdx)
    }

    fun moveQueueItem(fromIndex: Int, toIndex: Int) {
        if (_uiState.value.isRemoteControlling) return
        mediaBridge.moveQueueItem(fromIndex, toIndex)
    }

    fun clearQueue() {
        if (_uiState.value.isRemoteControlling) return
        pendingOriginDispatch = null
        mediaBridge.clearQueue()
        _uiState.update {
            it.copy(
                playbackOrigin = PlaybackOrigin.NonMix,
                showQueueSheet = false,
                showNowPlayingSheet = false,
            )
        }
        showNotice("Queue cleared")
    }

    fun toggleShuffle() {
        if (_uiState.value.isRemoteControlling) {
            val next = !(_uiState.value.controlledSnapshot?.shuffle ?: false)
            sendRemoteCommand(FfiConnectCommand.SetShuffle(next))
            return
        }
        mediaBridge.toggleShuffle()
    }

    fun cycleRepeatMode() {
        if (_uiState.value.isRemoteControlling) {
            val next = when (_uiState.value.controlledSnapshot?.repeatMode ?: FfiConnectRepeatMode.OFF) {
                FfiConnectRepeatMode.OFF -> FfiConnectRepeatMode.ALL
                FfiConnectRepeatMode.ALL -> FfiConnectRepeatMode.ONE
                FfiConnectRepeatMode.ONE -> FfiConnectRepeatMode.OFF
            }
            sendRemoteCommand(FfiConnectCommand.SetRepeat(next))
            return
        }
        mediaBridge.cycleRepeatMode()
    }

    fun setRemoteVolume(volume: Float) {
        if (!_uiState.value.isRemoteControlling) return
        val clamped = volume.takeIf { it.isFinite() }?.coerceIn(0f, 1f) ?: 1.0f
        _uiState.update {
            it.copy(
                optimisticRemoteVolume = clamped,
                optimisticRemoteMuted = if (clamped > 0f) false else it.optimisticRemoteMuted,
            )
        }
        sendRemoteCommand(FfiConnectCommand.SetVolume(clamped))
    }

    fun toggleRemoteMute() {
        if (!_uiState.value.isRemoteControlling) return
        val nextMuted = !_uiState.value.effectiveRemoteMuted
        _uiState.update { it.copy(optimisticRemoteMuted = nextMuted) }
        sendRemoteCommand(FfiConnectCommand.SetMute(nextMuted))
    }

    fun startTrackRadio() {
        if (_uiState.value.isRemoteControlling) {
            showNotice("Switch to this phone to start Track Radio")
            return
        }
        showNotice("Starting track radio...")
        viewModelScope.launch {
            val started = mediaBridge.sendCustomActionAndAwait(AutoCustomActions.ACTION_START_RADIO)
            if (started) {
                recordPlaybackDispatch(
                    origin = PlaybackOrigin.NonMix,
                    commitImmediately = true,
                )
            } else {
                showNotice("No similar tracks found for Track Radio")
            }
        }
    }

    /**
     * Opens a dedicated Mix Detail bottom sheet showing sleeve header, Play, Shuffle,
     * steering pills (if seasonal), and full tracklist.
     */
    fun openMixDetail(mix: ContextualMixUi) {
        mixDetailJob?.cancel()
        val gen = mixDetailGen.incrementAndGet()
        _uiState.update {
            it.copy(
                selectedMixDetail = MixDetailUi(
                    mix = mix,
                    tracks = emptyList(),
                    isLoading = true,
                    error = null,
                ),
            )
        }
        mixDetailJob = viewModelScope.launch {
            val resolved = resolveMixTracks(mix)
            if (mixDetailGen.get() != gen) return@launch
            resolved.fold(
                onSuccess = { tracks ->
                    _uiState.update { state ->
                        val cur = state.selectedMixDetail ?: return@update state
                        if (cur.mix.slug != mix.slug) return@update state
                        state.copy(
                            selectedMixDetail = cur.copy(
                                tracks = tracks,
                                isLoading = false,
                                error = null,
                            ),
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update { state ->
                        val cur = state.selectedMixDetail ?: return@update state
                        if (cur.mix.slug != mix.slug) return@update state
                        state.copy(
                            selectedMixDetail = cur.copy(
                                isLoading = false,
                                error = err.localizedMessage ?: "Failed to load ${mix.title}",
                            ),
                        )
                    }
                },
            )
        }
    }

    fun closeMixDetail() {
        mixDetailJob?.cancel()
        mixDetailGen.incrementAndGet()
        _uiState.update { it.copy(selectedMixDetail = null) }
    }

    fun loadInlineMixPreview(mix: ContextualMixUi) {
        val current = _uiState.value.inlineMixPreview
        if (current != null && current.slug == mix.slug && !current.isLoading && current.error == null) {
            return
        }
        inlinePreviewJob?.cancel()
        val gen = inlinePreviewGen.incrementAndGet()
        _uiState.update {
            it.copy(
                inlineMixPreview = InlineMixPreviewUi(
                    slug = mix.slug,
                    tracks = emptyList(),
                    isLoading = true,
                    error = null,
                ),
            )
        }
        inlinePreviewJob = viewModelScope.launch {
            val resolved = resolveMixTracks(mix)
            if (inlinePreviewGen.get() != gen) return@launch
            resolved.fold(
                onSuccess = { tracks ->
                    _uiState.update { state ->
                        val cur = state.inlineMixPreview ?: return@update state
                        if (cur.slug != mix.slug) return@update state
                        state.copy(
                            inlineMixPreview = cur.copy(
                                tracks = tracks,
                                isLoading = false,
                                error = null,
                            ),
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update { state ->
                        val cur = state.inlineMixPreview ?: return@update state
                        if (cur.slug != mix.slug) return@update state
                        state.copy(
                            inlineMixPreview = cur.copy(
                                isLoading = false,
                                error = err.localizedMessage ?: "Failed to load ${mix.title}",
                            ),
                        )
                    }
                },
            )
        }
    }

    fun clearInlineMixPreview() {
        inlinePreviewJob?.cancel()
        inlinePreviewGen.incrementAndGet()
        _uiState.update { it.copy(inlineMixPreview = null) }
    }

    fun playMixTrackAt(mix: ContextualMixUi, tracks: List<FfiTrack>, startIndex: Int) {
        if (tracks.isEmpty()) {
            playContextualMix(mix)
            return
        }
        val safeIdx = startIndex.coerceIn(0, tracks.lastIndex)
        playQueue(
            tracks = tracks,
            startIndex = safeIdx,
            sourceLabel = mix.title,
            origin = PlaybackOrigin.Mix(
                slug = mix.slug,
                playlistId = mix.navidromePlaylistId,
            ),
        )
    }

    fun playMixShuffled(mix: ContextualMixUi, tracks: List<FfiTrack>) {
        if (tracks.isEmpty()) {
            playContextualMix(mix)
            return
        }
        playQueue(
            tracks = tracks,
            startIndex = tracks.indices.random(),
            sourceLabel = mix.title,
            origin = PlaybackOrigin.Mix(
                slug = mix.slug,
                playlistId = mix.navidromePlaylistId,
            ),
            shuffle = true,
        )
    }

    private suspend fun resolveMixTracks(mix: ContextualMixUi): Result<List<FfiTrack>> {
        val core = SoulbeetCoreProvider.getOrNull()
        val cfg = _uiState.value.config

        if (cfg.isConfigured && !cfg.offlineOnly) {
            val remote = apiClient.fetchContextualMixPlaylist(cfg, mix.slug)
            if (remote.isSuccess) {
                val mixTracks = remote.getOrDefault(emptyList())
                val ids = mixTracks.map { it.songId }
                val localById = if (core != null && ids.isNotEmpty()) {
                    withContext(Dispatchers.IO) {
                        runCatching { core.getTracksByIds(ids) }
                            .getOrDefault(emptyList())
                            .associateBy { it.id }
                    }
                } else {
                    emptyMap()
                }
                val tracks = mixTracks.map { mt ->
                    localById[mt.songId]?.let { local ->
                        if (!mt.owned && !local.isDiscovery && !local.starred) {
                            local.copy(isDiscovery = true)
                        } else {
                            local
                        }
                    } ?: FfiTrack(
                        id = mt.songId,
                        title = mt.title,
                        artistId = null,
                        artistName = mt.artist,
                        albumId = null,
                        albumName = mt.album.orEmpty(),
                        trackNumber = null,
                        discNumber = null,
                        durationSecs = mt.durationSecs ?: 0L,
                        year = null,
                        genre = null,
                        bitRate = null,
                        suffix = null,
                        contentType = null,
                        sizeBytes = null,
                        coverArtId = mt.songId.takeIf { it.isNotBlank() },
                        path = null,
                        starred = mt.starred,
                        userRating = mt.rating.toLong(),
                        playCount = 0L,
                        lastPlayedAt = null,
                        musicbrainzId = null,
                        isDiscovery = !mt.owned,
                        rgTrackGain = null,
                        rgAlbumGain = null,
                        rgTrackPeak = null,
                        rgAlbumPeak = null,
                        updatedAt = 0L,
                    )
                }
                return Result.success(tracks)
            }
        }

        // Offline or network fallback: resolve from synced local playlist if available
        val syncedId = mix.navidromePlaylistId?.takeIf(String::isNotBlank)
            ?: _uiState.value.playlists.firstOrNull { pl ->
                pl.slug.equals(mix.slug, ignoreCase = true) || pl.name.equals(mix.title, ignoreCase = true)
            }?.id
        if (core != null && syncedId != null) {
            val localTracks = withContext(Dispatchers.IO) {
                runCatching { core.listTracksByPlaylist(syncedId) }.getOrDefault(emptyList())
            }
            return Result.success(localTracks)
        }
        if (mix.isPreparing && mix.trackCount == 0) {
            return Result.success(emptyList())
        }
        return Result.failure(IllegalStateException("Connect online or pin ${mix.title} to inspect tracks"))
    }

    /**
     * Click-through navigation from Now Playing "PLAYING FROM" header.
     */
    fun navigateFromNowPlayingSource() {
        val state = _uiState.value
        val pb = state.effectivePlayback
        if (pb.currentTrackId == null) return
        if (state.isRemoteControlling) {
            setShowConnectSheet(true)
            return
        }
        val source = pb.sourceLabel?.trim().orEmpty()
        setShowNowPlayingSheet(false)

        if (source.equals("Discovery Triage", ignoreCase = true) || source.equals("Discovery", ignoreCase = true)) {
            selectTab(AppTab.DISCOVER)
            return
        }
        if (source.equals("Starred", ignoreCase = true)) {
            setLibraryCategory(LibraryCategory.STARRED)
            selectTab(AppTab.LIBRARY)
            return
        }
        if (source.equals("Cached", ignoreCase = true) || source.equals("Offline Downloaded", ignoreCase = true)) {
            setLibraryCategory(LibraryCategory.OFFLINE)
            selectTab(AppTab.LIBRARY)
            return
        }
        if (source.isNotEmpty()) {
            state.contextualMixes.firstOrNull { it.title.equals(source, ignoreCase = true) }?.let { mix ->
                openMixDetail(mix)
                return
            }
            state.playlists.firstOrNull { it.name.equals(source, ignoreCase = true) }?.let { pl ->
                setLibraryCategory(LibraryCategory.PLAYLISTS)
                selectTab(AppTab.LIBRARY)
                openPlaylistDetail(pl)
                return
            }
            state.albums.firstOrNull { it.name.equals(source, ignoreCase = true) }?.let { al ->
                setLibraryCategory(LibraryCategory.ALBUMS)
                selectTab(AppTab.LIBRARY)
                openAlbumDetail(al)
                return
            }
            state.artists.firstOrNull { it.name.equals(source, ignoreCase = true) }?.let { ar ->
                setLibraryCategory(LibraryCategory.ARTISTS)
                selectTab(AppTab.LIBRARY)
                openArtistDetail(ar)
                return
            }
        }
        // Fallback: open current album if known, otherwise search source or album
        navigateFromNowPlayingAlbum()
    }

    /**
     * Click-through navigation from Now Playing track title / album to the album detail or Search.
     */
    fun navigateFromNowPlayingAlbum() {
        val state = _uiState.value
        val pb = state.effectivePlayback
        if (pb.currentTrackId == null) return
        setShowNowPlayingSheet(false)

        val albumId = state.effectiveTrackDetails?.albumId
        val matchedAlbum = albumId?.let { id -> state.albums.firstOrNull { it.id == id } }
            ?: pb.album.trim().takeIf { it.isNotEmpty() }?.let { albumName ->
                state.albums.firstOrNull { it.name.equals(albumName, ignoreCase = true) }
            }
        if (matchedAlbum != null) {
            setLibraryCategory(LibraryCategory.ALBUMS)
            selectTab(AppTab.LIBRARY)
            openAlbumDetail(matchedAlbum)
            return
        }
        val query = pb.album.trim().ifEmpty { pb.title.trim() }
        if (query.isNotEmpty()) {
            setSearchFilter(if (pb.album.isNotBlank()) SearchFilter.ALBUMS else SearchFilter.ALL)
            selectTab(AppTab.SEARCH)
            submitSearch(query)
        }
    }

    /**
     * Click-through navigation from Now Playing artist text to the artist detail or Search.
     */
    fun navigateFromNowPlayingArtist() {
        val state = _uiState.value
        val pb = state.effectivePlayback
        if (pb.currentTrackId == null) return
        setShowNowPlayingSheet(false)

        val artistId = state.effectiveTrackDetails?.artistId
        val matchedArtist = artistId?.let { id -> state.artists.firstOrNull { it.id == id } }
            ?: pb.artist.trim().takeIf { it.isNotEmpty() }?.let { artistName ->
                state.artists.firstOrNull { it.name.equals(artistName, ignoreCase = true) }
            }
        if (matchedArtist != null) {
            setLibraryCategory(LibraryCategory.ARTISTS)
            selectTab(AppTab.LIBRARY)
            openArtistDetail(matchedArtist)
            return
        }
        val query = pb.artist.trim()
        if (query.isNotEmpty()) {
            setSearchFilter(SearchFilter.ARTISTS)
            selectTab(AppTab.SEARCH)
            submitSearch(query)
        }
    }

    // =========================================================================
    // Curation (Keep, Star, Rate, 5-Second Undo Drop, Multi-Listener Guard)
    // =========================================================================

    fun keepDiscoveryTrack(trackId: String, discoveryTrackId: String? = null, title: String = "Track") {
        val guardKeys = listOfNotNull(trackId, discoveryTrackId)
            .filter { it.isNotBlank() }
            .distinct()
        if (guardKeys.isEmpty() || guardKeys.any { it in inFlightTriageIds }) return
        inFlightTriageIds.addAll(guardKeys)

        val hasTrackId = trackId.isNotBlank()
        val hasDiscoveryId = !discoveryTrackId.isNullOrBlank()
        val prevStateSnapshot = _uiState.value
        val prevDeck = prevStateSnapshot.triageDeck
        val prevRemoteTrackDetails = prevStateSnapshot.remoteTrackDetails
        val prevRemoteDiscoveryInfo = prevStateSnapshot.remoteDiscoveryInfo
        val prevRemoteQueueTracks = prevStateSnapshot.remoteQueueTracks
        val prevPlaybackCtx = if (hasTrackId && prevStateSnapshot.playback.currentTrackId == trackId) {
            prevStateSnapshot.playback.toTrackActionContext()
        } else {
            null
        }

        // Synchronous 0ms optimistic UI update before launching IO/MediaController work.
        hiddenTriageIds.update { it + guardKeys }
        _uiState.update { state ->
            val updatedRemoteDetails = if (hasTrackId && state.remoteTrackDetails?.id == trackId) {
                state.remoteTrackDetails.copy(isDiscovery = false)
            } else {
                state.remoteTrackDetails
            }
            val updatedRemoteDiscovery = if (hasTrackId && state.remoteDiscoveryInfo?.songId == trackId) {
                null
            } else {
                state.remoteDiscoveryInfo
            }
            val updatedRemoteQueue = if (hasTrackId && state.remoteQueueTracks.any { it.id == trackId }) {
                state.remoteQueueTracks.map { t -> if (t.id == trackId) t.copy(isDiscovery = false) else t }
            } else {
                state.remoteQueueTracks
            }
            state.copy(
                inFlightTriageIds = state.inFlightTriageIds + guardKeys,
                triageDeck = state.triageDeck.filterNot {
                    (hasDiscoveryId && it.discovery.id == discoveryTrackId) ||
                        (hasTrackId && it.discovery.songId == trackId)
                },
                playback = if (hasTrackId && state.playback.currentTrackId == trackId) {
                    state.playback.copy(isPendingDiscovery = false)
                } else {
                    state.playback
                },
                remoteTrackDetails = updatedRemoteDetails,
                remoteDiscoveryInfo = updatedRemoteDiscovery,
                remoteQueueTracks = updatedRemoteQueue,
            )
        }
        prevPlaybackCtx?.let { ctx ->
            SoulbeetMediaRepository.shared.updateTrackContext(
                ctx.copy(isPendingDiscovery = false),
            )
        }

        viewModelScope.launch {
            try {
                val core = SoulbeetCoreProvider.getOrNull()
                    ?: throw IllegalStateException("Core client is not initialized")
                val handledBySession = if (hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
                    mediaBridge.sendCustomActionAndAwait(AutoCustomActions.ACTION_KEEP_DISCOVERY)
                } else {
                    false
                }
                if (!handledBySession) {
                    withContext(Dispatchers.IO) {
                        core.enqueueMutation(
                            FfiOutboxMutation.Keep(
                                songId = trackId,
                                discoveryTrackId = discoveryTrackId,
                                targetFolderId = null,
                            ),
                        )
                        SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                    }
                    if (hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
                        _uiState.value.playback.toTrackActionContext()?.let { ctx ->
                            SoulbeetMediaRepository.shared.updateTrackContext(
                                ctx.copy(isPendingDiscovery = false),
                            )
                        }
                    }
                }
                refreshLibrarySnapshot()
                hiddenTriageIds.update { it - guardKeys.toSet() }
                showNotice("Kept \"$title\" in Library")
            } catch (e: Exception) {
                hiddenTriageIds.update { it - guardKeys.toSet() }
                _uiState.update { state ->
                    state.copy(
                        triageDeck = prevDeck,
                        playback = if (prevPlaybackCtx != null && hasTrackId && state.playback.currentTrackId == trackId) {
                            state.playback.copy(isPendingDiscovery = prevPlaybackCtx.isPendingDiscovery)
                        } else {
                            state.playback
                        },
                        remoteTrackDetails = if (hasTrackId && state.remoteTrackDetails?.id == trackId) {
                            prevRemoteTrackDetails
                        } else {
                            state.remoteTrackDetails
                        },
                        remoteDiscoveryInfo = if (hasTrackId && prevRemoteDiscoveryInfo?.songId == trackId) {
                            prevRemoteDiscoveryInfo
                        } else {
                            state.remoteDiscoveryInfo
                        },
                        remoteQueueTracks = if (hasTrackId && prevRemoteQueueTracks.any { it.id == trackId }) {
                            prevRemoteQueueTracks
                        } else {
                            state.remoteQueueTracks
                        },
                    )
                }
                if (prevPlaybackCtx != null && hasTrackId && _uiState.value.playback.currentTrackId == trackId) {
                    SoulbeetMediaRepository.shared.updateTrackContext(prevPlaybackCtx)
                }
                refreshLibrarySnapshot()
                showNotice("Failed to keep \"$title\": ${e.localizedMessage ?: "error"}", isError = true)
            } finally {
                inFlightTriageIds.removeAll(guardKeys.toSet())
                _uiState.update { it.copy(inFlightTriageIds = it.inFlightTriageIds - guardKeys.toSet()) }
            }
        }
    }

    fun dropDiscoveryTrackWithUndo(
        trackId: String,
        title: String,
        artist: String,
        discoveryTrackId: String? = null,
        sourceLabel: String? = "Discovery",
    ) {
        val guardKeys = listOfNotNull(trackId, discoveryTrackId)
            .filter { it.isNotBlank() }
            .distinct()
        if (guardKeys.isEmpty() || guardKeys.any { it in inFlightTriageIds }) return
        val hasTrackId = trackId.isNotBlank()
        val hasDiscoveryId = !discoveryTrackId.isNullOrBlank()
        hiddenTriageIds.update { it + guardKeys }
        _uiState.update { state ->
            state.copy(
                triageDeck = state.triageDeck.filterNot {
                    (hasDiscoveryId && it.discovery.id == discoveryTrackId) ||
                        (hasTrackId && it.discovery.songId == trackId)
                },
            )
        }
        if (hasTrackId) {
            mediaRepository.addPendingDropTrackId(trackId)
            val currentState = _uiState.value
            if (currentState.isRemoteControlling) {
                val remoteIndices = currentState.controlledSnapshot?.let { snap ->
                    findAllRemoteQueueIndicesForTrackId(snap, trackId)
                }.orEmpty()
                for (remoteIdx in remoteIndices) {
                    remoteCommandSender(FfiConnectCommand.RemoveFromQueue(index = remoteIdx))
                }
            } else {
                removeTrackFromQueueAction(trackId)
            }
        }
        undoController.scheduleDrop(
            PendingDropAction(
                trackId = trackId,
                title = title,
                artist = artist,
                discoveryTrackId = discoveryTrackId,
                mode = PendingDropMode.DropDiscovery,
                sourceLabel = sourceLabel,
                createdAtMs = System.currentTimeMillis(),
            ),
        )
    }

    fun undoPendingDrop() {
        undoController.undo()
    }

    fun toggleStarTrack(trackId: String, currentlyStarred: Boolean, discoveryTrackId: String? = null) {
        val nextStarred = !currentlyStarred
        val prevState = _uiState.value
        val prevRemoteTrackDetails = prevState.remoteTrackDetails
        val prevRemoteDiscoveryInfo = prevState.remoteDiscoveryInfo
        val prevRemoteQueueTracks = prevState.remoteQueueTracks
        _uiState.update { state ->
            applyOptimisticStarToRemoteState(
                state = state,
                trackId = trackId,
                starred = nextStarred,
            )
        }
        viewModelScope.launch {
            val handledBySession = if (_uiState.value.playback.currentTrackId == trackId) {
                mediaBridge.sendCustomActionAndAwait(AutoCustomActions.ACTION_STAR_TOGGLE)
            } else {
                false
            }
            if (!handledBySession) {
                val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
                val mutation = if (currentlyStarred) {
                    FfiOutboxMutation.Unstar(songId = trackId, discoveryTrackId = discoveryTrackId)
                } else {
                    FfiOutboxMutation.Star(songId = trackId, discoveryTrackId = discoveryTrackId)
                }
                val enqueueResult = withContext(Dispatchers.IO) {
                    runCatching {
                        core.enqueueMutation(mutation)
                        SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                    }
                }
                if (enqueueResult.isFailure) {
                    _uiState.update { state ->
                        state.copy(
                            remoteTrackDetails = if (state.remoteTrackDetails?.id == trackId) {
                                prevRemoteTrackDetails
                            } else {
                                state.remoteTrackDetails
                            },
                            remoteDiscoveryInfo = if (prevRemoteDiscoveryInfo?.songId == trackId) {
                                prevRemoteDiscoveryInfo
                            } else {
                                state.remoteDiscoveryInfo
                            },
                            remoteQueueTracks = if (prevRemoteQueueTracks.any { it.id == trackId }) {
                                prevRemoteQueueTracks
                            } else {
                                state.remoteQueueTracks
                            },
                        )
                    }
                    return@launch
                }
                if (_uiState.value.playback.currentTrackId == trackId) {
                    _uiState.value.playback.toTrackActionContext()?.let { ctx ->
                        SoulbeetMediaRepository.shared.updateTrackContext(
                            ctx.copy(
                                isStarred = nextStarred,
                                isPendingDiscovery = if (nextStarred) false else ctx.isPendingDiscovery,
                            ),
                        )
                    }
                }
            }
            refreshLibrarySnapshot()
        }
    }

    fun rateTrack(trackId: String, rating: Int, discoveryTrackId: String? = null) {
        val clamped = rating.coerceIn(0, 5)
        val prevState = _uiState.value
        val prevRemoteTrackDetails = prevState.remoteTrackDetails
        val prevRemoteQueueTracks = prevState.remoteQueueTracks
        _uiState.update { state ->
            applyOptimisticRatingToRemoteState(
                state = state,
                trackId = trackId,
                rating = clamped,
            )
        }
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val enqueueResult = withContext(Dispatchers.IO) {
                runCatching {
                    core.enqueueMutation(
                        FfiOutboxMutation.Rate(
                            songId = trackId,
                            rating = clamped.toUByte(),
                            discoveryTrackId = discoveryTrackId,
                        ),
                    )
                    SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext)
                }
            }
            if (enqueueResult.isFailure) {
                _uiState.update { state ->
                    state.copy(
                        remoteTrackDetails = if (state.remoteTrackDetails?.id == trackId) {
                            prevRemoteTrackDetails
                        } else {
                            state.remoteTrackDetails
                        },
                        remoteQueueTracks = if (prevRemoteQueueTracks.any { it.id == trackId }) {
                            prevRemoteQueueTracks
                        } else {
                            state.remoteQueueTracks
                        },
                    )
                }
                return@launch
            }
            if (_uiState.value.playback.currentTrackId == trackId) {
                _uiState.value.playback.toTrackActionContext()?.let { ctx ->
                    SoulbeetMediaRepository.shared.updateTrackContext(
                        ctx.copy(userRating = clamped),
                    )
                }
            }
            refreshLibrarySnapshot()
        }
    }

    /**
     * Initiates Multi-Listener Delete Guard inspection before removing a permanent library track.
     */
    fun requestLibraryTrackRemoval(songId: String, title: String, artist: String) {
        viewModelScope.launch {
            _uiState.update { it.copy(isLoadingGuard = true) }
            val cfg = _uiState.value.config
            val preview = if (cfg.offlineOnly || !cfg.isConfigured) {
                DeleteGuardPreviewUi(
                    songId = songId,
                    trackTitle = title,
                    trackArtist = artist,
                    isPendingDiscovery = false,
                    discoveryTrackId = null,
                    canDelete = false,
                    soleOwner = false,
                    otherListeners = emptyList(),
                    ownPlaylists = emptyList(),
                    blockReason = "Offline mode active: confirming will unstar and rate 1★ to hide from your mixes without deleting files.",
                    offlineFallback = true,
                )
            } else {
                apiClient.fetchGuardPreview(cfg, songId, title, artist).getOrElse {
                    DeleteGuardPreviewUi(
                        songId = songId,
                        trackTitle = title,
                        trackArtist = artist,
                        isPendingDiscovery = false,
                        discoveryTrackId = null,
                        canDelete = false,
                        soleOwner = false,
                        otherListeners = emptyList(),
                        ownPlaylists = emptyList(),
                        blockReason = "Could not verify household listeners right now. Confirming will unstar and hide from your mixes safely.",
                        offlineFallback = true,
                    )
                }
            }
            _uiState.update { it.copy(isLoadingGuard = false, guardSheetPreview = preview) }
        }
    }

    fun dismissGuardSheet() {
        _uiState.update { it.copy(guardSheetPreview = null) }
    }

    /**
     * Fetches the pre-delete summary for an album and opens `AlbumDeleteGuardSheet`.
     */
    fun requestAlbumDeletion(albumId: String, albumName: String, artistName: String) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to delete albums", isError = true)
            return
        }
        if (_uiState.value.albumDeleteInFlight) return
        albumGuardPreviewJob?.cancel()
        val gen = albumGuardPreviewGen.incrementAndGet()
        albumGuardPreviewJob = viewModelScope.launch {
            _uiState.update { it.copy(isLoadingGuard = true) }
            val outcome = apiClient.fetchAlbumGuardPreview(cfg, albumId, albumName, artistName)
            if (albumGuardPreviewGen.get() != gen) return@launch
            outcome.fold(
                onSuccess = { preview ->
                    _uiState.update {
                        it.copy(
                            isLoadingGuard = false,
                            albumGuardSheetPreview = preview,
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update { it.copy(isLoadingGuard = false) }
                    showNotice(
                        err.localizedMessage ?: "Could not inspect album for deletion",
                        isError = true,
                    )
                },
            )
        }
    }

    fun dismissAlbumGuardSheet() {
        if (_uiState.value.albumDeleteInFlight) return
        albumGuardPreviewJob?.cancel()
        albumGuardPreviewJob = null
        albumGuardPreviewGen.incrementAndGet()
        _uiState.update { it.copy(isLoadingGuard = false, albumGuardSheetPreview = null) }
    }

    fun confirmAlbumDeletion(preview: AlbumDeleteGuardPreviewUi) {
        if (preview.isHardBlocked) {
            _uiState.update { it.copy(albumGuardSheetPreview = null) }
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to delete albums", isError = true)
            return
        }
        if (_uiState.value.albumDeleteInFlight) return
        _uiState.update { it.copy(albumDeleteInFlight = true) }
        val protectOnly = preview.isProtectAll
        viewModelScope.launch {
            try {
                val idempotencyKey = "drop-album-${preview.albumId}-${System.currentTimeMillis()}"
                val result = dropAlbumAction(cfg, preview.albumId, idempotencyKey, protectOnly)
                result.fold(
                    onSuccess = { res ->
                        val deletedSet = res.deletedSongIds.toSet()
                        val protectedSet = res.protectedSongIds.toSet()
                        purgeAlbumDeletionFromQueue(res.deletedSongIds, protectedSet)
                        val fullAlbumRemoved = !protectOnly &&
                            res.protectedTracks == 0 &&
                            res.blockedTracks == 0 &&
                            (res.deletedTracks > 0 || res.droppedDiscoveryTracks > 0)

                        val pinTarget = FfiPinTarget.Album(preview.albumId)
                        val cancelledPinTargets = mutableListOf<FfiPinTarget>()
                        if (fullAlbumRemoved) {
                            cancelledPinTargets.add(pinTarget)
                        }
                        for (sid in res.deletedSongIds) {
                            cancelledPinTargets.add(FfiPinTarget.Track(sid))
                        }
                        for (target in cancelledPinTargets) {
                            val activePinJob = pinOperationJobs.remove(target)
                            activePinJob?.cancel()
                            if (activePinJob != null) {
                                withTimeoutOrNull(1_500L) {
                                    runCatching { activePinJob.join() }
                                }
                            }
                        }

                        val core = coreClientProvider()
                        if (core != null) {
                            withContext(ioDispatcher) {
                                if (fullAlbumRemoved) {
                                    runCatching { core.deleteAlbumLocal(preview.albumId) }
                                } else if (res.deletedSongIds.isNotEmpty()) {
                                    runCatching { core.deleteTracksLocal(res.deletedSongIds) }
                                }
                            }
                        }

                        if (fullAlbumRemoved && _uiState.value.selectedContainer?.id == preview.albumId) {
                            containerDetailJob?.cancel()
                            containerDetailJob = null
                            containerDetailGeneration.incrementAndGet()
                        }

                        fun updateTrackList(tracks: List<FfiTrack>): List<FfiTrack> {
                            return tracks.mapNotNull { track ->
                                when {
                                    track.id in deletedSet -> null
                                    track.id in protectedSet -> track.copy(starred = false, userRating = 1L)
                                    else -> track
                                }
                            }
                        }

                        val cancelledTargetSet = cancelledPinTargets.toSet()
                        _uiState.update { state ->
                            val nextContainer = state.selectedContainer?.let { container ->
                                when {
                                    fullAlbumRemoved && container.id == preview.albumId -> null
                                    deletedSet.isNotEmpty() || protectedSet.isNotEmpty() -> container.copy(
                                        tracks = updateTrackList(container.tracks),
                                    )
                                    else -> container
                                }
                            }
                            state.copy(
                                albumGuardSheetPreview = null,
                                albumDeleteInFlight = false,
                                albums = if (fullAlbumRemoved) {
                                    state.albums.filterNot { it.id == preview.albumId }
                                } else {
                                    state.albums
                                },
                                quickResume = if (fullAlbumRemoved) {
                                    state.quickResume.filterNot {
                                        it.id == "alb:${preview.albumId}" || it.id == "album:${preview.albumId}"
                                    }
                                } else {
                                    state.quickResume
                                },
                                pinnedTargets = if (cancelledTargetSet.isNotEmpty()) {
                                    state.pinnedTargets.filterNot { it.target in cancelledTargetSet }
                                } else {
                                    state.pinnedTargets
                                },
                                pinningTargets = if (cancelledTargetSet.isNotEmpty()) {
                                    state.pinningTargets - cancelledTargetSet
                                } else {
                                    state.pinningTargets
                                },
                                unpinningTargets = if (cancelledTargetSet.isNotEmpty()) {
                                    state.unpinningTargets - cancelledTargetSet
                                } else {
                                    state.unpinningTargets
                                },
                                libraryTracks = if (deletedSet.isNotEmpty() || protectedSet.isNotEmpty()) {
                                    updateTrackList(state.libraryTracks)
                                } else {
                                    state.libraryTracks
                                },
                                starredTracks = if (deletedSet.isNotEmpty() || protectedSet.isNotEmpty()) {
                                    state.starredTracks.filterNot { it.id in deletedSet || it.id in protectedSet }
                                } else {
                                    state.starredTracks
                                },
                                recentTracks = if (deletedSet.isNotEmpty() || protectedSet.isNotEmpty()) {
                                    updateTrackList(state.recentTracks)
                                } else {
                                    state.recentTracks
                                },
                                offlineTracks = if (deletedSet.isNotEmpty() || protectedSet.isNotEmpty()) {
                                    updateTrackList(state.offlineTracks)
                                } else {
                                    state.offlineTracks
                                },
                                offlineTrackIds = if (deletedSet.isNotEmpty()) {
                                    state.offlineTrackIds - deletedSet
                                } else {
                                    state.offlineTrackIds
                                },
                                selectedContainer = nextContainer,
                            )
                        }
                        showNotice(res.message)
                        refreshLibrarySnapshot()
                    },
                    onFailure = { err ->
                        _uiState.update { it.copy(albumDeleteInFlight = false) }
                        showNotice(
                            err.localizedMessage ?: "Album deletion failed",
                            isError = true,
                        )
                    },
                )
            } finally {
                _uiState.update { it.copy(albumDeleteInFlight = false) }
            }
        }
    }

    internal fun purgeAlbumDeletionFromQueue(
        deletedSongIds: List<String>,
        protectedSongIds: Set<String>,
    ) {
        val currentState = _uiState.value
        if (currentState.isRemoteControlling) {
            val remoteIndices = currentState.controlledSnapshot?.let { snap ->
                val allIndices = LinkedHashSet<UInt>()
                for (sid in deletedSongIds) {
                    allIndices.addAll(findAllRemoteQueueIndicesForTrackId(snap, sid))
                }
                allIndices.sortedDescending()
            }.orEmpty()
            for (remoteIdx in remoteIndices) {
                remoteCommandSender(FfiConnectCommand.RemoveFromQueue(index = remoteIdx))
            }
            if (protectedSongIds.isNotEmpty() && currentState.controlledSnapshot?.songId in protectedSongIds) {
                remoteCommandSender(FfiConnectCommand.Next)
            }
        } else {
            for (sid in deletedSongIds) {
                removeTrackFromQueueAction(sid)
            }
            if (protectedSongIds.isNotEmpty() && currentState.playback.currentTrackId in protectedSongIds) {
                skipNextAction()
            }
        }
    }

    fun confirmGuardedRemoval(preview: DeleteGuardPreviewUi) {
        _uiState.update { it.copy(guardSheetPreview = null) }
        val mode = preview.toPendingDropMode()
        if (preview.songId.isNotBlank()) {
            mediaRepository.addPendingDropTrackId(preview.songId)
            val currentState = _uiState.value
            if (currentState.isRemoteControlling) {
                val remoteIndices = currentState.controlledSnapshot?.let { snap ->
                    findAllRemoteQueueIndicesForTrackId(snap, preview.songId)
                }.orEmpty()
                for (remoteIdx in remoteIndices) {
                    remoteCommandSender(FfiConnectCommand.RemoveFromQueue(index = remoteIdx))
                }
            } else {
                removeTrackFromQueueAction(preview.songId)
            }
        }
        val sourceLabel = when (mode) {
            PendingDropMode.DropDiscovery -> "Discovery"
            PendingDropMode.DeleteFromLibrary -> "Library"
            PendingDropMode.UnstarAndHide -> "your mixes"
        }
        undoController.scheduleDrop(
            PendingDropAction(
                trackId = preview.songId,
                title = preview.trackTitle,
                artist = preview.trackArtist,
                discoveryTrackId = preview.discoveryTrackId,
                mode = mode,
                sourceLabel = sourceLabel,
                createdAtMs = System.currentTimeMillis(),
            ),
        )
    }

    internal suspend fun commitDropMutation(action: PendingDropAction) {
        try {
            val core = coreClientProvider() ?: return
            val keysToRelease = listOfNotNull(action.trackId, action.discoveryTrackId)
                .filter { it.isNotBlank() }
                .toSet()
            val enqueued = withContext(ioDispatcher) {
                runCatching {
                    for (mutation in action.toMutations()) {
                        core.enqueueMutation(mutation)
                    }
                }.also { result ->
                    if (result.isSuccess) {
                        runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext) }
                    }
                }.isSuccess
            }
            if (!enqueued && keysToRelease.isNotEmpty()) {
                hiddenTriageIds.update { it - keysToRelease }
            }
            if (enqueued &&
                (action.mode == PendingDropMode.DeleteFromLibrary ||
                    action.mode == PendingDropMode.DropDiscovery) &&
                action.trackId.isNotBlank()
            ) {
                val trackPinTarget = FfiPinTarget.Track(action.trackId)
                val activePinJob = withContext(Dispatchers.Main.immediate) {
                    removeTrackFromQueueAction(action.trackId)
                    pinOperationJobs.remove(trackPinTarget)
                }
                activePinJob?.cancel()
                if (activePinJob != null) {
                    withTimeoutOrNull(1_500L) {
                        runCatching { activePinJob.join() }
                    }
                }
                // For DropDiscovery, OutboxMutation.Drop deletes local track/sonic/offline rows
                // while keeping the discovery_tracks 'removed' tombstone so sync cannot resurrect it.
                if (action.mode == PendingDropMode.DeleteFromLibrary) {
                    withContext(ioDispatcher) {
                        runCatching { core.deleteTracksLocal(listOf(action.trackId)) }
                    }
                }
                _uiState.update { state ->
                    state.copy(
                        libraryTracks = state.libraryTracks.filterNot { it.id == action.trackId },
                        starredTracks = state.starredTracks.filterNot { it.id == action.trackId },
                        recentTracks = state.recentTracks.filterNot { it.id == action.trackId },
                        offlineTracks = state.offlineTracks.filterNot { it.id == action.trackId },
                        offlineTrackIds = state.offlineTrackIds - action.trackId,
                        pinnedTargets = state.pinnedTargets.filterNot { it.target == trackPinTarget },
                        pinningTargets = state.pinningTargets - trackPinTarget,
                        unpinningTargets = state.unpinningTargets - trackPinTarget,
                        selectedContainer = state.selectedContainer?.let { container ->
                            container.copy(
                                tracks = container.tracks.filterNot { it.id == action.trackId },
                            )
                        },
                    )
                }
            }
            refreshLibrarySnapshot()
            if (enqueued && keysToRelease.isNotEmpty()) {
                hiddenTriageIds.update { it - keysToRelease }
            }
        } finally {
            if (action.trackId.isNotBlank() && undoController.pending.value?.trackId != action.trackId) {
                mediaRepository.removePendingDropTrackId(action.trackId)
            }
        }
    }

    // =========================================================================
    // Discover 2.0: Culture Steering & Taste DNA
    // =========================================================================

    fun steerSeasonalPack(slug: String, steering: CultureSteeringOption) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to steer seasonal culture ratio")
            return
        }
        val mySessionGen = sessionGen.get()
        val mySteerGen = steerJobGen.incrementAndGet()
        freshLocationMixesJob?.cancel()
        freshLocationMixesJob = null
        contextualMixesGen.incrementAndGet()
        steerJob?.cancel()
        steerJob = viewModelScope.launch {
            _uiState.update { it.copy(steeringInFlight = true) }
            try {
                apiClient.steerSeasonalPack(cfg, slug, steering).fold(
                    onSuccess = { updated ->
                        if (sessionGen.get() != mySessionGen || !_uiState.value.config.isConfigured) {
                            return@fold
                        }
                        var shouldReloadDetail = false
                        var persistedMixes: List<ContextualMixUi> = emptyList()
                        var applied = false
                        _uiState.update { state ->
                            shouldReloadDetail = false
                            persistedMixes = emptyList()
                            applied = false
                            if (sessionGen.get() != mySessionGen || !state.config.isConfigured) {
                                return@update state
                            }
                            applied = true
                            val nextMixes = state.contextualMixes
                                .map { if (it.slug == updated.slug) updated else it }
                                .filterNot { it.kind == "seasonal" && it.trackCount == 0 && !it.isPreparing }
                            persistedMixes = nextMixes
                            val isEmptySeasonal = updated.kind == "seasonal" && updated.trackCount == 0 && !updated.isPreparing
                            val nextDetail = state.selectedMixDetail?.let { detail ->
                                if (detail.mix.slug == updated.slug) {
                                    if (isEmptySeasonal) {
                                        null
                                    } else {
                                        shouldReloadDetail = true
                                        detail.copy(mix = updated, isLoading = true)
                                    }
                                } else {
                                    detail
                                }
                            }
                            state.copy(
                                steeringInFlight = false,
                                contextualMixes = nextMixes,
                                selectedMixDetail = nextDetail,
                            )
                        }
                        if (!applied) return@fold
                        if (sessionGen.get() == mySessionGen && _uiState.value.config.isConfigured) {
                            withContext(Dispatchers.IO) {
                                if (sessionGen.get() == mySessionGen && _uiState.value.config.isConfigured) {
                                    runCatching {
                                        discoveryCache.saveMixes(cfg.serverUrl, cfg.username, persistedMixes)
                                    }
                                }
                            }
                        }
                        if (shouldReloadDetail && sessionGen.get() == mySessionGen && _uiState.value.config.isConfigured) {
                            openMixDetail(updated)
                        }
                        syncDiscoveryProgressPolling()
                        if (sessionGen.get() == mySessionGen && _uiState.value.config.isConfigured) {
                            showNotice("Steered mix to ${steering.shortLabel}")
                        }
                    },
                    onFailure = { err ->
                        if (sessionGen.get() != mySessionGen || !_uiState.value.config.isConfigured) {
                            return@fold
                        }
                        _uiState.update { it.copy(steeringInFlight = false) }
                        showNotice(err.localizedMessage ?: "Unable to update mix steering", isError = true)
                    },
                )
            } finally {
                if (steerJobGen.get() == mySteerGen) {
                    _uiState.update { it.copy(steeringInFlight = false) }
                }
            }
        }
    }

    fun setLiveWeatherLocationEnabled(enabled: Boolean) {
        val wasEnabled = _uiState.value.liveWeatherLocationEnabled
        val updatedCfg = _uiState.value.config.copy(liveWeatherLocationEnabled = enabled)
        _uiState.update {
            it.copy(
                config = updatedCfg,
                liveWeatherLocationEnabled = enabled,
            )
        }
        if (!enabled) {
            SoulbeetCoreProvider.getOrNull()?.let { core ->
                runCatching { core.setWeatherCoordinates(null, null) }
            }
        }
        if (wasEnabled != enabled) {
            showNotice(
                if (enabled) {
                    "Live approximate location enabled for weather mixes"
                } else {
                    "Live approximate location disabled"
                },
            )
        }
        if ((wasEnabled != enabled || enabled) && updatedCfg.isConfigured && !updatedCfg.offlineOnly) {
            refreshRemoteDiscoveryData(updatedCfg)
        }
        if (wasEnabled != enabled && updatedCfg.isConfigured && !updatedCfg.offlineOnly) {
            forceSyncCoreContextualMixesForAuto()
        }
        viewModelScope.launch {
            prefsStore.setLiveWeatherLocationEnabled(enabled)
        }
    }

    fun showMessage(message: String) {
        showNotice(message)
    }

    fun updateCultureProfile(
        homeCountry: String?,
        localCultureRatio: Float,
        weatherCity: String? = null,
    ) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to edit Taste & Weather")
            return
        }
        val mySessionGen = sessionGen.get()
        cultureUpdateJob?.cancel()
        cultureUpdateJob = viewModelScope.launch {
            apiClient.updateCultureProfile(cfg, homeCountry, localCultureRatio, weatherCity).fold(
                onSuccess = { updated ->
                    if (sessionGen.get() != mySessionGen || !_uiState.value.config.isConfigured) {
                        return@fold
                    }
                    cultureProfileGen.incrementAndGet()
                    var applied = false
                    _uiState.update { state ->
                        applied = false
                        if (sessionGen.get() != mySessionGen || !state.config.isConfigured) {
                            return@update state
                        }
                        applied = true
                        state.copy(
                            cultureProfile = updated,
                            hasLoadedCultureProfile = true,
                            showCultureEditor = false,
                        )
                    }
                    if (!applied) return@fold
                    if (sessionGen.get() == mySessionGen && _uiState.value.config.isConfigured) {
                        withContext(Dispatchers.IO) {
                            if (sessionGen.get() == mySessionGen && _uiState.value.config.isConfigured) {
                                runCatching {
                                    discoveryCache.saveCultureProfile(cfg.serverUrl, cfg.username, updated)
                                }
                            }
                        }
                    }
                    if (sessionGen.get() != mySessionGen || !_uiState.value.config.isConfigured) {
                        return@fold
                    }
                    showNotice("Taste & Weather settings saved")
                    val latestCfg = _uiState.value.config
                    refreshRemoteDiscoveryData(latestCfg)
                    if (latestCfg.isConfigured && !latestCfg.offlineOnly) {
                        forceSyncCoreContextualMixesForAuto()
                    }
                },
                onFailure = { err ->
                    if (sessionGen.get() != mySessionGen || !_uiState.value.config.isConfigured) {
                        return@fold
                    }
                    showNotice(err.localizedMessage ?: "Failed to update Taste & Weather", isError = true)
                },
            )
        }
    }

    // =========================================================================
    // Unified Search, Remote Drill-Down & 1-Tap Acquire & Play
    // =========================================================================

    fun onSearchQueryChanged(query: String) {
        val trimmed = query.trim()
        if (trimmed.isEmpty()) {
            localSearchJob?.cancel()
            remoteSearchJob?.cancel()
            localSearchGen.incrementAndGet()
            remoteSearchGen.incrementAndGet()
            _uiState.update {
                it.copy(
                    searchQuery = query,
                    searchResults = null,
                    isSearching = false,
                    isSearchingRemote = false,
                    remoteSearchError = null,
                )
            }
            return
        }
        launchSplitSearch(
            query = trimmed,
            displayQuery = query,
            localDelayMs = LOCAL_SEARCH_DEBOUNCE_MS,
            remoteDelayMs = REMOTE_SEARCH_DEBOUNCE_MS,
            isOfflineOnly = _uiState.value.config.offlineOnly,
        )
    }

    fun submitSearch(query: String = _uiState.value.searchQuery) {
        val trimmed = query.trim()
        if (trimmed.isEmpty()) {
            localSearchJob?.cancel()
            remoteSearchJob?.cancel()
            localSearchGen.incrementAndGet()
            remoteSearchGen.incrementAndGet()
            _uiState.update {
                it.copy(
                    searchQuery = trimmed,
                    searchResults = null,
                    isSearching = false,
                    isSearchingRemote = false,
                    remoteSearchError = null,
                )
            }
            return
        }
        viewModelScope.launch { prefsStore.addRecentSearch(trimmed) }
        launchSplitSearch(
            query = trimmed,
            displayQuery = trimmed,
            localDelayMs = 0L,
            remoteDelayMs = 0L,
            isOfflineOnly = _uiState.value.config.offlineOnly,
        )
    }

    fun clearRecentSearches() {
        viewModelScope.launch { prefsStore.clearRecentSearches() }
    }

    fun setSearchFilter(filter: SearchFilter) {
        _uiState.update { it.copy(searchFilter = filter) }
    }

    fun searchDeepCatalogMusicBrainz() {
        val trimmed = _uiState.value.searchQuery.trim()
        if (trimmed.isEmpty()) return
        if (_uiState.value.config.offlineOnly) {
            showNotice("Connect online to search MusicBrainz")
            return
        }
        remoteSearchJob?.cancel()
        val rGen = remoteSearchGen.incrementAndGet()
        _uiState.update { it.copy(isSearchingRemote = true, remoteSearchError = null) }
        remoteSearchJob = viewModelScope.launch {
            runRemoteSearch(query = trimmed, provider = "musicbrainz", gen = rGen, isOfflineOnly = false)
        }
    }

    private fun launchSplitSearch(
        query: String,
        localDelayMs: Long,
        remoteDelayMs: Long,
        isOfflineOnly: Boolean,
        displayQuery: String? = null,
    ) {
        localSearchJob?.cancel()
        remoteSearchJob?.cancel()
        val lGen = localSearchGen.incrementAndGet()
        val rGen = remoteSearchGen.incrementAndGet()

        _uiState.update { state ->
            val prevResults = state.searchResults
            val prevQuery = prevResults?.query?.trim().orEmpty()
            val keepPreviousResults = prevResults != null && prevQuery.isNotEmpty() && (
                query.startsWith(prevQuery, ignoreCase = true) ||
                    prevQuery.startsWith(query, ignoreCase = true)
                )
            val nextResults = when {
                !keepPreviousResults -> null
                isOfflineOnly -> prevResults.copy(
                    offlineOnly = true,
                    onlineTracks = emptyList(),
                    onlineAlbums = emptyList(),
                    onlineArtists = emptyList(),
                    remoteProvider = null,
                    remoteFallbackUsed = false,
                )
                else -> prevResults
            }
            state.copy(
                searchQuery = displayQuery ?: state.searchQuery,
                searchResults = nextResults,
                isSearching = true,
                isSearchingRemote = !isOfflineOnly,
                remoteSearchError = null,
            )
        }

        localSearchJob = viewModelScope.launch {
            if (localDelayMs > 0L) delay(localDelayMs)
            runLocalSearch(query = query, gen = lGen, isOfflineOnly = isOfflineOnly)
        }

        if (!isOfflineOnly) {
            remoteSearchJob = viewModelScope.launch {
                if (remoteDelayMs > 0L) delay(remoteDelayMs)
                runRemoteSearch(query = query, provider = null, gen = rGen, isOfflineOnly = false)
            }
        }
    }

    private suspend fun runLocalSearch(query: String, gen: Long, isOfflineOnly: Boolean) {
        val core = SoulbeetCoreProvider.getOrNull()
        if (core == null) {
            if (localSearchGen.get() == gen) {
                _uiState.update { it.copy(isSearching = false) }
            }
            return
        }
        val local = try {
            withContext(Dispatchers.IO) {
                core.searchLocal(query = query, limit = 30u)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        }
        if (localSearchGen.get() != gen || !_uiState.value.searchQuery.trim().equals(query, ignoreCase = true)) {
            return
        }
        _uiState.update { state ->
            state.copy(
                searchResults = if (local != null) {
                    mergeLocalSearchResults(
                        current = state.searchResults,
                        local = local,
                        isOfflineOnly = isOfflineOnly,
                    )
                } else {
                    state.searchResults
                },
                isSearching = false,
            )
        }
    }

    private suspend fun runRemoteSearch(query: String, provider: String?, gen: Long, isOfflineOnly: Boolean) {
        val core = SoulbeetCoreProvider.getOrNull()
        if (core == null || isOfflineOnly) {
            if (remoteSearchGen.get() == gen) {
                _uiState.update { it.copy(isSearchingRemote = false) }
            }
            return
        }
        try {
            val remote = withContext(Dispatchers.IO) {
                core.searchRemote(query = query, provider = provider, limit = 20u)
            }
            if (remoteSearchGen.get() != gen || !_uiState.value.searchQuery.trim().equals(query, ignoreCase = true)) {
                return
            }
            _uiState.update { state ->
                state.copy(
                    searchResults = mergeRemoteCatalogResults(
                        current = state.searchResults,
                        query = query,
                        remote = remote,
                    ),
                    isSearchingRemote = false,
                    remoteSearchError = null,
                )
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (remoteSearchGen.get() != gen) return
            _uiState.update {
                it.copy(
                    isSearchingRemote = false,
                    remoteSearchError = e.localizedMessage ?: "Catalog search failed",
                )
            }
        }
    }

    fun openRemoteAlbum(album: FfiOnlineAlbumMatch, returnToArtist: FfiOnlineArtistMatch? = null) {
        if (_uiState.value.config.offlineOnly) {
            showNotice("Connect online to view catalog album")
            return
        }
        remoteAlbumJob?.cancel()
        downloadAlbumJob?.cancel()
        downloadAlbumGen.incrementAndGet()
        val gen = remoteAlbumGen.incrementAndGet()
        _uiState.update {
            it.copy(
                remoteAlbumDetail = RemoteAlbumDetailUi(
                    album = album,
                    tracks = emptyList(),
                    isLoading = true,
                    error = null,
                    isDownloading = false,
                    downloadMessage = null,
                    downloadIsError = false,
                    returnToArtist = returnToArtist,
                ),
            )
        }
        remoteAlbumJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (remoteAlbumGen.get() == gen) {
                    _uiState.update { state ->
                        state.copy(
                            remoteAlbumDetail = state.remoteAlbumDetail?.copy(
                                isLoading = false,
                                error = "Core client is not initialized",
                            ),
                        )
                    }
                }
                return@launch
            }
            try {
                val detail: FfiRemoteAlbumDetail = withContext(Dispatchers.IO) {
                    core.getRemoteAlbum(album.id)
                }
                if (remoteAlbumGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            album = detail.album,
                            tracks = detail.tracks,
                            isLoading = false,
                            error = null,
                        ),
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (remoteAlbumGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            isLoading = false,
                            error = e.localizedMessage ?: "Failed to load album tracks",
                        ),
                    )
                }
            }
        }
    }

    fun closeRemoteAlbum() {
        remoteAlbumJob?.cancel()
        remoteAlbumGen.incrementAndGet()
        downloadAlbumJob?.cancel()
        downloadAlbumGen.incrementAndGet()
        val returnArtist = _uiState.value.remoteAlbumDetail?.returnToArtist
        val currentArtistSheet = _uiState.value.remoteArtistDetail
        _uiState.update { it.copy(remoteAlbumDetail = null) }
        if (returnArtist != null && currentArtistSheet == null) {
            openRemoteArtist(returnArtist)
        }
    }

    fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            _uiState.update { state ->
                val current = state.remoteAlbumDetail ?: return@update state
                if (current.album.id != album.id) return@update state
                state.copy(
                    remoteAlbumDetail = current.copy(
                        isDownloading = false,
                        downloadMessage = "Connect online to download albums",
                        downloadIsError = true,
                    ),
                )
            }
            return
        }
        val activeDetail = _uiState.value.remoteAlbumDetail
        if (activeDetail != null && activeDetail.album.id == album.id && activeDetail.isDownloading) {
            return
        }
        downloadAlbumJob?.cancel()
        val gen = downloadAlbumGen.incrementAndGet()
        _uiState.update { state ->
            val current = state.remoteAlbumDetail ?: return@update state
            if (current.album.id != album.id) return@update state
            state.copy(
                remoteAlbumDetail = current.copy(
                    isDownloading = true,
                    downloadMessage = null,
                    downloadIsError = false,
                ),
            )
        }
        downloadAlbumJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (downloadAlbumGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    if (current.album.id != album.id) return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            isDownloading = false,
                            downloadMessage = "Core client is not initialized",
                            downloadIsError = true,
                        ),
                    )
                }
                return@launch
            }
            try {
                withContext(Dispatchers.IO) {
                    core.downloadRemoteAlbum(album)
                }
                if (downloadAlbumGen.get() != gen) return@launch
                val displayMsg = formatDownloadAlbumQueuedMessage(album.title)
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    if (current.album.id != album.id) return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            isDownloading = false,
                            downloadMessage = displayMsg,
                            downloadIsError = false,
                        ),
                    )
                }
                showNotice(displayMsg)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (downloadAlbumGen.get() != gen) return@launch
                val errMsg = e.localizedMessage ?: "Failed to queue album download"
                _uiState.update { state ->
                    val current = state.remoteAlbumDetail ?: return@update state
                    if (current.album.id != album.id) return@update state
                    state.copy(
                        remoteAlbumDetail = current.copy(
                            isDownloading = false,
                            downloadMessage = errMsg,
                            downloadIsError = true,
                        ),
                    )
                }
            }
        }
    }

    fun openRemoteArtist(artist: FfiOnlineArtistMatch) {
        if (_uiState.value.config.offlineOnly) {
            showNotice("Connect online to view catalog artist")
            return
        }
        remoteAlbumJob?.cancel()
        remoteAlbumGen.incrementAndGet()
        downloadAlbumJob?.cancel()
        downloadAlbumGen.incrementAndGet()
        remoteArtistJob?.cancel()
        val gen = remoteArtistGen.incrementAndGet()
        _uiState.update {
            it.copy(
                remoteAlbumDetail = null,
                remoteArtistDetail = RemoteArtistDetailUi(
                    artist = artist,
                    detail = null,
                    isLoading = true,
                    error = null,
                ),
            )
        }
        remoteArtistJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (remoteArtistGen.get() == gen) {
                    _uiState.update { state ->
                        state.copy(
                            remoteArtistDetail = state.remoteArtistDetail?.copy(
                                isLoading = false,
                                error = "Core client is not initialized",
                            ),
                        )
                    }
                }
                return@launch
            }
            try {
                val detail = withContext(Dispatchers.IO) {
                    core.getRemoteArtist(artistId = artist.id, name = artist.name)
                }
                if (remoteArtistGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteArtistDetail ?: return@update state
                    if (detail != null) {
                        state.copy(
                            remoteArtistDetail = current.copy(
                                artist = detail.artist,
                                detail = detail,
                                isLoading = false,
                                error = null,
                            ),
                        )
                    } else {
                        state.copy(
                            remoteArtistDetail = current.copy(
                                isLoading = false,
                                error = "Artist details were not found in the catalog",
                            ),
                        )
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (remoteArtistGen.get() != gen) return@launch
                _uiState.update { state ->
                    val current = state.remoteArtistDetail ?: return@update state
                    state.copy(
                        remoteArtistDetail = current.copy(
                            isLoading = false,
                            error = e.localizedMessage ?: "Failed to load artist details",
                        ),
                    )
                }
            }
        }
    }

    fun closeRemoteArtist() {
        remoteArtistJob?.cancel()
        _uiState.update { it.copy(remoteArtistDetail = null) }
    }

    fun acquireAndPlayTrack(match: FfiOnlineTrackMatch) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Acquire & Play requires an online connection")
            return
        }
        val key = acquireTrackKey(match)
        if (_uiState.value.acquiringStages.containsKey(key)) return

        viewModelScope.launch {
            _uiState.update { it.copy(acquiringStages = it.acquiringStages + (key to "ACQUIRING…")) }
            val outcome = apiClient.acquireAndPlay(
                config = cfg,
                artist = match.artist,
                title = match.title,
                album = match.album.trim().takeIf { it.isNotEmpty() },
                recordingMbid = match.mbid.trim().takeIf { it.isNotEmpty() },
                durationSecs = match.durationSecs.toLong().takeIf { it > 0L },
            )
            when (outcome) {
                is AcquireAndPlayOutcome.AlreadyOwned -> {
                    _uiState.update { it.copy(acquiringStages = it.acquiringStages - key) }
                    playAcquiredSongById(outcome.songId, match.title)
                }

                is AcquireAndPlayOutcome.Queued -> {
                    showNotice("Acquiring \"${match.title}\"…")
                    val terminal = apiClient.observeAcquireAndPlay(
                        config = cfg,
                        requestId = outcome.requestId,
                        onStage = { stageLabel ->
                            _uiState.update { st ->
                                st.copy(acquiringStages = st.acquiringStages + (key to stageLabel))
                            }
                        },
                    )
                    _uiState.update { it.copy(acquiringStages = it.acquiringStages - key) }
                    when (terminal) {
                        is AcquireWsEvent.Ready -> {
                            val songId = terminal.songId
                            if (!songId.isNullOrBlank()) {
                                playAcquiredSongById(songId, match.title)
                            } else {
                                val core = SoulbeetCoreProvider.getOrNull()
                                pushWeatherCoordinatesToCore(core, _uiState.value.config)
                                withContext(Dispatchers.IO) {
                                    runCatching { core?.syncNow(forceFull = false) }
                                }
                                refreshLibrarySnapshot()
                                showNotice("\"${match.title}\" imported into library")
                            }
                        }

                        is AcquireWsEvent.NeedsManualChoice -> {
                            showNotice("\"${match.title}\" needs attention in Transfers")
                            setShowTransfersSheet(true)
                        }

                        is AcquireWsEvent.Failed -> {
                            showNotice(terminal.message)
                        }

                        is AcquireWsEvent.Progress -> Unit
                    }
                }

                is AcquireAndPlayOutcome.Failed -> {
                    _uiState.update { it.copy(acquiringStages = it.acquiringStages - key) }
                    showNotice(outcome.message)
                }
            }
        }
    }

    private suspend fun playAcquiredSongById(songId: String, fallbackTitle: String) {
        val core = SoulbeetCoreProvider.getOrNull()
        val track = withContext(Dispatchers.IO) {
            core?.getTrack(songId) ?: run {
                pushWeatherCoordinatesToCore(core, _uiState.value.config)
                runCatching { core?.syncNow(forceFull = false) }
                core?.getTrack(songId)
            }
        }
        refreshLibrarySnapshot()
        if (track != null) {
            playTrack(track, sourceLabel = "Acquire & Play")
            if (!_uiState.value.isRemoteControlling) {
                showNotice("Playing \"${track.title}\"")
            }
        } else {
            playContainer("${AutoBrowseTree.PREFIX_TRACK}$songId", fallbackTitle)
        }
    }

    // =========================================================================
    // Library Categories, Pinning & Container Drill-Down
    // =========================================================================

    fun setLibraryCategory(category: LibraryCategory) {
        var shouldLoadTracks = false
        _uiState.update { state ->
            val needLoad = category == LibraryCategory.TRACKS &&
                state.libraryTracks.isEmpty() &&
                !state.libraryTracksLoading
            shouldLoadTracks = needLoad
            state.copy(
                libraryCategory = category,
                libraryTracksLoading = if (needLoad) true else state.libraryTracksLoading,
                libraryTracksError = if (needLoad) null else state.libraryTracksError,
            )
        }
        if (shouldLoadTracks) {
            loadLibraryTracks(reset = true)
        }
    }

    fun loadLibraryTracks(reset: Boolean = true, debounceMs: Long = 0L) {
        libraryTracksJob?.cancel()
        val gen = libraryTracksGen.incrementAndGet()
        val snapshot = _uiState.value
        val startOffset = if (reset) 0 else snapshot.libraryTracksNextOffset
        val query = snapshot.libraryTrackQuery.trim().takeIf { it.isNotEmpty() }
        val sort = snapshot.libraryTrackSort
        val ascending = snapshot.libraryTrackSortAsc
        val offlineOnly = snapshot.config.offlineOnly

        _uiState.update {
            it.copy(
                libraryTracksLoading = true,
                libraryTracksError = null,
            )
        }

        libraryTracksJob = viewModelScope.launch {
            if (debounceMs > 0L) {
                delay(debounceMs)
                if (libraryTracksGen.get() != gen) return@launch
            }
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (libraryTracksGen.get() == gen) {
                    _uiState.update {
                        it.copy(
                            libraryTracksLoading = false,
                            libraryTracksHasMore = false,
                        )
                    }
                }
                return@launch
            }
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    core.listTracks(
                        query = query,
                        sort = sort,
                        ascending = ascending,
                        offlineOnly = offlineOnly,
                        starredOnly = false,
                        limit = 100u,
                        offset = startOffset.toUInt(),
                    )
                }
            }
            if (libraryTracksGen.get() != gen) return@launch
            result.fold(
                onSuccess = { page ->
                    val total = page.totalCount.toLong()
                    val nextOffset = startOffset + page.tracks.size
                    val hasMore = page.tracks.isNotEmpty() && nextOffset.toLong() < total
                    _uiState.update { state ->
                        val merged = if (reset) {
                            page.tracks
                        } else {
                            (state.libraryTracks + page.tracks).distinctBy { it.id }
                        }
                        state.copy(
                            libraryTracks = merged,
                            libraryTracksTotal = total,
                            libraryTracksNextOffset = nextOffset,
                            libraryTracksHasMore = hasMore,
                            libraryTracksLoading = false,
                            libraryTracksError = null,
                        )
                    }
                },
                onFailure = { err ->
                    _uiState.update {
                        it.copy(
                            libraryTracksNextOffset = if (reset) 0 else it.libraryTracksNextOffset,
                            libraryTracksLoading = false,
                            libraryTracksHasMore = false,
                            libraryTracksError = err.localizedMessage ?: "Failed to load tracks",
                        )
                    }
                },
            )
        }
    }

    fun loadMoreLibraryTracks() {
        val state = _uiState.value
        if (state.libraryTracksLoading || !state.libraryTracksHasMore || state.libraryTracksError != null) return
        loadLibraryTracks(reset = false)
    }

    fun retryLibraryTracks() {
        val state = _uiState.value
        if (state.libraryTracksLoading) return
        loadLibraryTracks(reset = state.libraryTracks.isEmpty() || state.libraryTracksNextOffset == 0)
    }

    fun setLibraryTrackSort(sort: FfiTrackSort) {
        val current = _uiState.value
        val nextAsc = if (current.libraryTrackSort == sort) {
            !current.libraryTrackSortAsc
        } else {
            defaultAscendingForTrackSort(sort)
        }
        _uiState.update {
            it.copy(
                libraryTrackSort = sort,
                libraryTrackSortAsc = nextAsc,
            )
        }
        loadLibraryTracks(reset = true)
    }

    fun toggleLibraryTrackSortOrder() {
        _uiState.update { it.copy(libraryTrackSortAsc = !it.libraryTrackSortAsc) }
        loadLibraryTracks(reset = true)
    }

    fun setLibraryTrackQuery(query: String) {
        _uiState.update { it.copy(libraryTrackQuery = query) }
        loadLibraryTracks(reset = true, debounceMs = if (query.isBlank()) 0L else 200L)
    }

    private suspend fun fetchAllMatchingLibraryTracks(
        core: CoreClient,
        state: AppUiState,
        maxTracks: Int = 5000,
    ): List<FfiTrack> {
        val query = state.libraryTrackQuery.trim().takeIf { it.isNotEmpty() }
        val collected = ArrayList<FfiTrack>()
        val seen = HashSet<String>()
        var offset = 0
        while (collected.size < maxTracks) {
            val remaining = maxTracks - collected.size
            val pageLimit = remaining.coerceAtMost(500).toUInt()
            val page = core.listTracks(
                query = query,
                sort = state.libraryTrackSort,
                ascending = state.libraryTrackSortAsc,
                offlineOnly = state.config.offlineOnly,
                starredOnly = false,
                limit = pageLimit,
                offset = offset.toUInt(),
            )
            if (page.tracks.isEmpty()) break
            for (track in page.tracks) {
                if (seen.add(track.id)) {
                    collected.add(track)
                }
            }
            offset += page.tracks.size
            if (offset.toLong() >= page.totalCount.toLong() || page.tracks.size < pageLimit.toInt()) {
                break
            }
        }
        return collected
    }

    fun playAllLibraryTracks() {
        val state = _uiState.value
        if (state.libraryTracksTotal <= 0L) return
        if (!state.libraryTracksHasMore &&
            state.libraryTracks.size.toLong() >= state.libraryTracksTotal &&
            state.libraryTracks.isNotEmpty()
        ) {
            libraryTracksActionJob?.cancel()
            playQueue(state.libraryTracks, startIndex = 0, sourceLabel = "Tracks")
            return
        }
        libraryTracksActionJob?.cancel()
        libraryTracksActionJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val tracks = withContext(Dispatchers.IO) {
                runCatching { fetchAllMatchingLibraryTracks(core, state, maxTracks = 5000) }
                    .getOrDefault(state.libraryTracks)
            }
            if (tracks.isNotEmpty()) {
                playQueue(tracks, startIndex = 0, sourceLabel = "Tracks")
            }
        }
    }

    fun playShuffledLibraryTracks() {
        val state = _uiState.value
        if (state.libraryTracksTotal <= 0L) return
        if (!state.libraryTracksHasMore &&
            state.libraryTracks.size.toLong() >= state.libraryTracksTotal &&
            state.libraryTracks.isNotEmpty()
        ) {
            libraryTracksActionJob?.cancel()
            playQueue(
                tracks = state.libraryTracks,
                startIndex = state.libraryTracks.indices.random(),
                sourceLabel = "Tracks",
                shuffle = true,
            )
            return
        }
        libraryTracksActionJob?.cancel()
        libraryTracksActionJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val tracks = withContext(Dispatchers.IO) {
                runCatching { fetchAllMatchingLibraryTracks(core, state, maxTracks = 5000) }
                    .getOrDefault(state.libraryTracks)
            }
            if (tracks.isNotEmpty()) {
                playQueue(
                    tracks = tracks,
                    startIndex = tracks.indices.random(),
                    sourceLabel = "Tracks",
                    shuffle = true,
                )
            }
        }
    }

    fun isPinned(target: FfiPinTarget): Boolean =
        _uiState.value.pinnedTargets.any { it.target == target }

    fun togglePin(target: FfiPinTarget, label: String) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        val currentState = _uiState.value
        val currentlyPinned = currentState.pinnedTargets.any { it.target == target }
        val currentlyDownloading = currentState.pinningTargets.containsKey(target)
        val currentlyUnpinning = currentState.unpinningTargets.contains(target)

        if ((currentlyPinned || currentlyDownloading) && !currentlyUnpinning) {
            val priorJob = pinOperationJobs[target]
            priorJob?.cancel()
            _uiState.update { state ->
                val nextPins = state.pinnedTargets.filterNot { it.target == target }
                val nextContainer = state.selectedContainer?.let { cur ->
                    if (cur.pinTarget == target) cur.copy(isPinned = false) else cur
                }
                state.copy(
                    pinnedTargets = nextPins,
                    pinningTargets = state.pinningTargets - target,
                    unpinningTargets = state.unpinningTargets + target,
                    selectedContainer = nextContainer,
                )
            }
            showNotice("Removed offline download for $label")
            lateinit var unpinJob: Job
            unpinJob = viewModelScope.launch(start = CoroutineStart.LAZY) {
                var cancelledByNewerOp = false
                try {
                    if (priorJob != null) {
                        withTimeoutOrNull(1_500L) {
                            runCatching { priorJob.join() }
                        }
                    }
                    ensureActive()
                    val unpinResult = withContext(Dispatchers.IO) {
                        runCatching { core.unpin(target) }
                    }
                    unpinResult.exceptionOrNull()?.let { err ->
                        if (err is CancellationException) throw err
                    }
                    unpinResult.onFailure { err ->
                        showNotice(
                            err.localizedMessage ?: "Failed to remove offline download for $label",
                            isError = true,
                        )
                    }
                } catch (ce: CancellationException) {
                    cancelledByNewerOp = true
                    throw ce
                } finally {
                    if (pinOperationJobs[target] === unpinJob) {
                        pinOperationJobs.remove(target)
                        _uiState.update { it.copy(unpinningTargets = it.unpinningTargets - target) }
                        if (!cancelledByNewerOp) {
                            refreshLibrarySnapshot()
                        }
                    }
                }
            }
            pinOperationJobs[target] = unpinJob
            unpinJob.start()
            return
        }

        // Optimistically show downloading state immediately on tap.
        val priorJob = pinOperationJobs[target]
        priorJob?.cancel()
        val nowEpochSecs = System.currentTimeMillis() / 1000L
        _uiState.update { state ->
            val nextPins = if (state.pinnedTargets.any { it.target == target }) {
                state.pinnedTargets
            } else {
                state.pinnedTargets + FfiPinState(target = target, pinnedAt = nowEpochSecs)
            }
            val nextContainer = state.selectedContainer?.let { cur ->
                if (cur.pinTarget == target) cur.copy(isPinned = true) else cur
            }
            state.copy(
                pinnedTargets = nextPins,
                pinningTargets = state.pinningTargets + (target to PinDownloadProgress(0, 0)),
                unpinningTargets = state.unpinningTargets - target,
                selectedContainer = nextContainer,
            )
        }

        lateinit var downloadJob: Job
        downloadJob = viewModelScope.launch(start = CoroutineStart.LAZY) {
            var cancelledByUser = false
            try {
                if (priorJob != null) {
                    withTimeoutOrNull(1_500L) {
                        runCatching { priorJob.join() }
                    }
                }
                ensureActive()
                val pinResult = withContext(Dispatchers.IO) {
                    runCatching { core.pin(target) }
                }
                pinResult.exceptionOrNull()?.let { err ->
                    if (err is CancellationException) throw err
                }
                val missing = pinResult.getOrElse { err ->
                    _uiState.update { state ->
                        val nextContainer = state.selectedContainer?.let { cur ->
                            if (cur.pinTarget == target) cur.copy(isPinned = false) else cur
                        }
                        state.copy(
                            pinnedTargets = state.pinnedTargets.filterNot { it.target == target },
                            pinningTargets = state.pinningTargets - target,
                            selectedContainer = nextContainer,
                        )
                    }
                    showNotice(
                        err.localizedMessage ?: "Failed to download $label for offline",
                        isError = true,
                    )
                    return@launch
                }

                if (missing.isEmpty()) {
                    showNotice("$label is ready offline")
                    return@launch
                }

                if (core.isOfflineOnly()) {
                    val unit = if (missing.size == 1) "track" else "tracks"
                    showNotice("Saved $label for offline · ${missing.size} $unit will download when online")
                    return@launch
                }

                val immediateBatch = missing.take(IMMEDIATE_PIN_DOWNLOAD_CAP)
                val batchTotal = immediateBatch.size
                _uiState.update { state ->
                    if (pinOperationJobs[target] === downloadJob) {
                        state.copy(
                            pinningTargets = state.pinningTargets + (target to PinDownloadProgress(0, batchTotal)),
                        )
                    } else {
                        state
                    }
                }
                val startMsg = if (missing.size > IMMEDIATE_PIN_DOWNLOAD_CAP) {
                    "Downloading $label for offline (${missing.size} tracks)..."
                } else {
                    val unit = if (missing.size == 1) "track" else "tracks"
                    "Downloading $label for offline (${missing.size} $unit)..."
                }
                showNotice(startMsg)

                val profile = _uiState.value.config.toQualityProfile()
                val completedCount = java.util.concurrent.atomic.AtomicInteger(0)
                val succeededCount = java.util.concurrent.atomic.AtomicInteger(0)
                val failedCount = java.util.concurrent.atomic.AtomicInteger(0)
                val downloadSemaphore = Semaphore(3)

                withContext(Dispatchers.IO) {
                    coroutineScope {
                        immediateBatch.map { trackId ->
                            async {
                                downloadSemaphore.withPermit {
                                    ensureActive()
                                    val outcome = runCatching {
                                        core.downloadTrack(
                                            trackId = trackId,
                                            profile = profile,
                                            pinned = false,
                                            pinSource = label,
                                        )
                                    }
                                    outcome.exceptionOrNull()?.let { err ->
                                        if (err is CancellationException) throw err
                                    }
                                    val succeeded = outcome.isSuccess
                                    if (succeeded) {
                                        succeededCount.incrementAndGet()
                                    } else {
                                        failedCount.incrementAndGet()
                                    }
                                    val done = completedCount.incrementAndGet()
                                    _uiState.update { state ->
                                        val nextOffline = if (succeeded) {
                                            state.offlineTrackIds + trackId
                                        } else {
                                            state.offlineTrackIds
                                        }
                                        val nextPinning = if (state.pinningTargets.containsKey(target)) {
                                            state.pinningTargets + (target to PinDownloadProgress(done, batchTotal))
                                        } else {
                                            state.pinningTargets
                                        }
                                        state.copy(
                                            offlineTrackIds = nextOffline,
                                            pinningTargets = nextPinning,
                                        )
                                    }
                                }
                            }
                        }.awaitAll()
                    }
                }

                val succeeded = succeededCount.get()
                val failed = failedCount.get()
                when {
                    succeeded == 0 && failed > 0 -> {
                        showNotice("Failed to download $label for offline", isError = true)
                    }
                    failed > 0 -> {
                        showNotice(
                            "Downloaded $succeeded of $batchTotal tracks for $label ($failed failed)",
                            isError = true,
                        )
                    }
                    missing.size > IMMEDIATE_PIN_DOWNLOAD_CAP -> {
                        enqueueImmediateAutoCache(_uiState.value.config.qualityProfileKey)
                        showNotice("Downloaded $batchTotal tracks for $label · caching remaining in background")
                    }
                    else -> {
                        showNotice("$label is ready offline")
                    }
                }
            } catch (ce: CancellationException) {
                cancelledByUser = true
                throw ce
            } finally {
                if (pinOperationJobs[target] === downloadJob) {
                    pinOperationJobs.remove(target)
                    _uiState.update { it.copy(pinningTargets = it.pinningTargets - target) }
                    if (!cancelledByUser) {
                        refreshLibrarySnapshot()
                    }
                }
            }
        }
        pinOperationJobs[target] = downloadJob
        downloadJob.start()
    }

    private fun enqueueImmediateAutoCache(qualityProfile: String) {
        runCatching {
            val constraints = Constraints.Builder()
                .setRequiredNetworkType(NetworkType.CONNECTED)
                .build()
            val input = Data.Builder()
                .putBoolean(OfflineSyncWorker.KEY_DRAIN_OUTBOX, false)
                .putBoolean(OfflineSyncWorker.KEY_RUN_SYNC, false)
                .putBoolean(OfflineSyncWorker.KEY_RUN_AUTO_CACHE, true)
                .putString(OfflineSyncWorker.KEY_QUALITY_PROFILE, qualityProfile)
                .build()
            val request = OneTimeWorkRequestBuilder<OfflineSyncWorker>()
                .setConstraints(constraints)
                .setInputData(input)
                .build()
            WorkManager.getInstance(appContext).enqueueUniqueWork(
                WORK_IMMEDIATE_AUTO_CACHE,
                ExistingWorkPolicy.REPLACE,
                request,
            )
        }
    }

    fun openPlaylistDetail(playlist: FfiPlaylist) {
        containerDetailJob?.cancel()
        val gen = containerDetailGeneration.incrementAndGet()
        val target = FfiPinTarget.Playlist(playlist.id)
        val isStaticUser = isOwnedStaticUserPlaylist(playlist, _uiState.value.config.username)
        val initialSubtitle = if (playlist.songCount == 1L) "1 track" else "${playlist.songCount} tracks"
        _uiState.update { state ->
            state.copy(
                selectedContainer = ContainerDetailUi(
                    id = playlist.id,
                    kind = if (isStaticUser) ContainerKind.USER_PLAYLIST else ContainerKind.SMART_PLAYLIST,
                    title = playlist.name,
                    subtitle = initialSubtitle,
                    comment = playlist.comment,
                    coverArtId = playlist.coverArtId,
                    pinTarget = target,
                    isPinned = state.pinnedTargets.any { it.target == target },
                    tracks = emptyList(),
                    slug = playlist.slug,
                    playlistKind = playlist.kind,
                    isLoading = true,
                ),
            )
        }
        containerDetailJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (containerDetailGeneration.get() == gen) {
                    _uiState.update { state ->
                        if (containerDetailGeneration.get() != gen) return@update state
                        val cur = state.selectedContainer ?: return@update state
                        if (cur.id != playlist.id) return@update state
                        state.copy(selectedContainer = cur.copy(isLoading = false))
                    }
                }
                return@launch
            }
            val tracks = withContext(Dispatchers.IO) {
                runCatching { core.listTracksByPlaylist(playlist.id) }.getOrDefault(emptyList())
            }
            if (containerDetailGeneration.get() != gen) return@launch
            _uiState.update { state ->
                if (containerDetailGeneration.get() != gen) return@update state
                val cur = state.selectedContainer
                state.copy(
                    selectedContainer = ContainerDetailUi(
                        id = playlist.id,
                        kind = if (isStaticUser) ContainerKind.USER_PLAYLIST else ContainerKind.SMART_PLAYLIST,
                        title = cur?.takeIf { it.id == playlist.id }?.title ?: playlist.name,
                        subtitle = if (tracks.size == 1) "1 track" else "${tracks.size} tracks",
                        comment = cur?.takeIf { it.id == playlist.id }?.comment ?: playlist.comment,
                        coverArtId = playlist.coverArtId,
                        pinTarget = target,
                        isPinned = state.pinnedTargets.any { it.target == target },
                        tracks = tracks,
                        slug = playlist.slug,
                        playlistKind = playlist.kind,
                        isLoading = false,
                    ),
                )
            }
        }
    }

    fun openAlbumDetail(album: FfiAlbum) {
        containerDetailJob?.cancel()
        val gen = containerDetailGeneration.incrementAndGet()
        val target = FfiPinTarget.Album(album.id)
        val subtitle = buildString {
            append(album.artistName)
            album.year?.let { y -> append(" · $y") }
        }
        _uiState.update { state ->
            state.copy(
                selectedContainer = ContainerDetailUi(
                    id = album.id,
                    kind = ContainerKind.ALBUM,
                    title = album.name,
                    subtitle = subtitle,
                    coverArtId = album.coverArtId,
                    pinTarget = target,
                    isPinned = state.pinnedTargets.any { it.target == target },
                    tracks = emptyList(),
                    isLoading = true,
                ),
            )
        }
        containerDetailJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (containerDetailGeneration.get() == gen) {
                    _uiState.update { state ->
                        if (containerDetailGeneration.get() != gen) return@update state
                        val cur = state.selectedContainer ?: return@update state
                        if (cur.id != album.id) return@update state
                        state.copy(selectedContainer = cur.copy(isLoading = false))
                    }
                }
                return@launch
            }
            val tracks = withContext(Dispatchers.IO) {
                runCatching { core.listTracksByAlbum(album.id) }.getOrDefault(emptyList())
            }
            if (containerDetailGeneration.get() != gen) return@launch
            _uiState.update { state ->
                if (containerDetailGeneration.get() != gen) return@update state
                state.copy(
                    selectedContainer = ContainerDetailUi(
                        id = album.id,
                        kind = ContainerKind.ALBUM,
                        title = album.name,
                        subtitle = subtitle,
                        coverArtId = album.coverArtId,
                        pinTarget = target,
                        isPinned = state.pinnedTargets.any { it.target == target },
                        tracks = tracks,
                        isLoading = false,
                    ),
                )
            }
        }
    }

    fun openArtistDetail(artist: FfiArtist) {
        containerDetailJob?.cancel()
        val gen = containerDetailGeneration.incrementAndGet()
        val target = FfiPinTarget.Artist(artist.id)
        val initialSubtitle = if (artist.albumCount == 1L) "1 album" else "${artist.albumCount} albums"
        _uiState.update { state ->
            state.copy(
                selectedContainer = ContainerDetailUi(
                    id = artist.id,
                    kind = ContainerKind.ARTIST,
                    title = artist.name,
                    subtitle = initialSubtitle,
                    coverArtId = artist.coverArtId,
                    pinTarget = target,
                    isPinned = state.pinnedTargets.any { it.target == target },
                    tracks = emptyList(),
                    isLoading = true,
                ),
            )
        }
        containerDetailJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (containerDetailGeneration.get() == gen) {
                    _uiState.update { state ->
                        if (containerDetailGeneration.get() != gen) return@update state
                        val cur = state.selectedContainer ?: return@update state
                        if (cur.id != artist.id) return@update state
                        state.copy(selectedContainer = cur.copy(isLoading = false))
                    }
                }
                return@launch
            }
            val tracks = withContext(Dispatchers.IO) {
                val albums = runCatching { core.listAlbums(artist.id) }.getOrDefault(emptyList())
                albums.flatMap { al ->
                    if (containerDetailGeneration.get() != gen) return@withContext emptyList()
                    runCatching { core.listTracksByAlbum(al.id) }.getOrDefault(emptyList())
                }
            }
            if (containerDetailGeneration.get() != gen) return@launch
            _uiState.update { state ->
                if (containerDetailGeneration.get() != gen) return@update state
                state.copy(
                    selectedContainer = ContainerDetailUi(
                        id = artist.id,
                        kind = ContainerKind.ARTIST,
                        title = artist.name,
                        subtitle = "${artist.albumCount} albums · ${tracks.size} tracks",
                        coverArtId = artist.coverArtId,
                        pinTarget = target,
                        isPinned = state.pinnedTargets.any { it.target == target },
                        tracks = tracks,
                        isLoading = false,
                    ),
                )
            }
        }
    }

    fun closeContainerDetail() {
        containerDetailJob?.cancel()
        containerDetailJob = null
        containerDetailGeneration.incrementAndGet()
        albumGuardPreviewJob?.cancel()
        albumGuardPreviewJob = null
        albumGuardPreviewGen.incrementAndGet()
        _uiState.update { it.copy(selectedContainer = null, isLoadingGuard = false) }
    }

    // =========================================================================
    // Static Playlist Management (Create, Rename/Edit, Delete, Add/Remove Tracks)
    // =========================================================================

    private fun tryAcquirePlaylistMutation(): Boolean {
        while (true) {
            val current = _uiState.value
            if (current.playlistMutationInFlight) return false
            if (_uiState.compareAndSet(current, current.copy(playlistMutationInFlight = true))) {
                return true
            }
        }
    }

    fun openAddToPlaylist(track: FfiTrack) {
        _uiState.update { it.copy(addToPlaylistTrack = track) }
    }

    fun dismissAddToPlaylist() {
        _uiState.update { it.copy(addToPlaylistTrack = null) }
    }

    fun createPlaylist(
        name: String,
        comment: String? = null,
        initialTrack: FfiTrack? = null,
    ) {
        val trimmedName = name.trim()
        if (trimmedName.isEmpty()) {
            showNotice("Playlist name cannot be empty", isError = true)
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to create a playlist", isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        viewModelScope.launch {
            try {
                val result = apiClient.createPlaylist(
                    config = cfg,
                    name = trimmedName,
                    comment = comment?.trim()?.takeIf { it.isNotEmpty() },
                    public = null,
                    songIds = initialTrack?.let { listOf(it.id) },
                )
                result.fold(
                    onSuccess = { created ->
                        _uiState.update {
                            it.copy(
                                addToPlaylistTrack = if (initialTrack != null) null else it.addToPlaylistTrack,
                            )
                        }
                        syncAndRefreshPlaylists()
                        val msg = if (initialTrack != null) {
                            "Created \"${created.name}\" with \"${initialTrack.title}\""
                        } else {
                            "Created playlist \"${created.name}\""
                        }
                        showNotice(msg)
                    },
                    onFailure = { err ->
                        showNotice(err.localizedMessage ?: "Failed to create playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    fun updatePlaylist(playlistId: String, name: String, comment: String?) {
        val trimmedName = name.trim()
        if (trimmedName.isEmpty()) {
            showNotice("Playlist name cannot be empty", isError = true)
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to edit playlists", isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        viewModelScope.launch {
            try {
                val result = apiClient.updatePlaylist(
                    config = cfg,
                    playlistId = playlistId,
                    name = trimmedName,
                    comment = comment?.trim().orEmpty(),
                    public = null,
                )
                result.fold(
                    onSuccess = { updated ->
                        val resolvedName = updated.name.ifBlank { trimmedName }
                        val resolvedComment = updated.comment.takeIf { it.isNotBlank() }
                        _uiState.update { state ->
                            val nextContainer = state.selectedContainer?.let { cur ->
                                if (cur.isStaticUserPlaylist && cur.id == playlistId) {
                                    cur.copy(
                                        title = resolvedName,
                                        comment = resolvedComment,
                                    )
                                } else {
                                    cur
                                }
                            }
                            val nextPlaylists = state.playlists.map { pl ->
                                if (pl.id == playlistId) {
                                    pl.copy(name = resolvedName, comment = resolvedComment)
                                } else {
                                    pl
                                }
                            }
                            state.copy(
                                playlists = nextPlaylists,
                                selectedContainer = nextContainer,
                            )
                        }
                        syncAndRefreshPlaylists()
                        showNotice("Updated \"$resolvedName\"")
                    },
                    onFailure = { err ->
                        showNotice(err.localizedMessage ?: "Failed to update playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    fun deletePlaylist(playlistId: String, playlistName: String): Boolean {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to delete playlists", isError = true)
            return false
        }
        if (!tryAcquirePlaylistMutation()) return false
        _uiState.update { it.copy(deletingPlaylistId = playlistId) }
        viewModelScope.launch {
            try {
                val result = apiClient.deletePlaylist(cfg, playlistId)
                result.fold(
                    onSuccess = {
                        val pinTarget = FfiPinTarget.Playlist(playlistId)
                        val activePinJob = pinOperationJobs.remove(pinTarget)
                        activePinJob?.cancel()
                        if (activePinJob != null) {
                            withTimeoutOrNull(1_500L) {
                                runCatching { activePinJob.join() }
                            }
                        }
                        val core = SoulbeetCoreProvider.getOrNull()
                        if (core != null) {
                            withContext(Dispatchers.IO) {
                                runCatching { core.deletePlaylistLocal(playlistId) }
                            }
                        }
                        if (_uiState.value.selectedContainer?.id == playlistId) {
                            containerDetailJob?.cancel()
                            containerDetailJob = null
                            containerDetailGeneration.incrementAndGet()
                        }
                        _uiState.update { state ->
                            val nextContainer = if (state.selectedContainer?.id == playlistId) {
                                null
                            } else {
                                state.selectedContainer
                            }
                            state.copy(
                                playlists = state.playlists.filterNot { it.id == playlistId },
                                quickResume = state.quickResume.filterNot { it.id == "pl:$playlistId" },
                                pinnedTargets = state.pinnedTargets.filterNot { it.target == pinTarget },
                                pinningTargets = state.pinningTargets - pinTarget,
                                unpinningTargets = state.unpinningTargets - pinTarget,
                                selectedContainer = nextContainer,
                                playlistMutationInFlight = false,
                                deletingPlaylistId = if (state.deletingPlaylistId == playlistId) null else state.deletingPlaylistId,
                            )
                        }
                        showNotice("Deleted playlist \"$playlistName\"")
                        viewModelScope.launch {
                            syncAndRefreshPlaylists()
                        }
                    },
                    onFailure = { err ->
                        showNotice(err.localizedMessage ?: "Failed to delete playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { state ->
                    state.copy(
                        playlistMutationInFlight = false,
                        deletingPlaylistId = if (state.deletingPlaylistId == playlistId) null else state.deletingPlaylistId,
                    )
                }
            }
        }
        return true
    }

    fun addTrackToPlaylist(playlist: FfiPlaylist, track: FfiTrack) {
        val cfg = _uiState.value.config
        if (!isOwnedStaticUserPlaylist(playlist, cfg.username)) {
            showNotice("Only playlists you own can be edited", isError = true)
            return
        }
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to add tracks to playlists", isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        viewModelScope.launch {
            try {
                val result = apiClient.addPlaylistTracks(cfg, playlist.id, listOf(track.id))
                result.fold(
                    onSuccess = {
                        _uiState.update { it.copy(addToPlaylistTrack = null) }
                        syncAndRefreshPlaylists(reloadContainerPlaylistId = playlist.id)
                        showNotice("Added \"${track.title}\" to \"${playlist.name}\"")
                    },
                    onFailure = { err ->
                        showNotice(err.localizedMessage ?: "Failed to add track to playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    /**
     * Removes a track from a static user playlist via `POST /api/playlists/remove-tracks`.
     * Never deletes the user's audio file from the music library.
     */
    fun removeTrackFromPlaylist(playlistId: String, track: FfiTrack) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice("Connect online to edit playlist tracks", isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        val openGen = containerDetailGeneration.get()
        var removedEntries: List<Pair<Int, FfiTrack>> = emptyList()
        _uiState.update { state ->
            val cur = state.selectedContainer
            if (cur != null && cur.isStaticUserPlaylist && cur.id == playlistId) {
                val matches = buildList {
                    cur.tracks.forEachIndexed { idx, t ->
                        if (t.id == track.id) add(idx to t)
                    }
                }
                removedEntries = matches
                if (matches.isEmpty()) {
                    state
                } else {
                    val remaining = cur.tracks.filterNot { it.id == track.id }
                    state.copy(
                        selectedContainer = cur.copy(
                            tracks = remaining,
                            subtitle = if (remaining.size == 1) "1 track" else "${remaining.size} tracks",
                        ),
                    )
                }
            } else {
                removedEntries = emptyList()
                state
            }
        }
        viewModelScope.launch {
            try {
                val result = apiClient.removePlaylistTracks(cfg, playlistId, listOf(track.id))
                result.fold(
                    onSuccess = {
                        syncAndRefreshPlaylists(reloadContainerPlaylistId = playlistId)
                        showNotice("Removed \"${track.title}\" from playlist")
                    },
                    onFailure = { err ->
                        if (removedEntries.isNotEmpty() && containerDetailGeneration.get() == openGen) {
                            _uiState.update { state ->
                                if (containerDetailGeneration.get() != openGen) return@update state
                                val cur = state.selectedContainer ?: return@update state
                                if (!cur.isStaticUserPlaylist || cur.id != playlistId) return@update state
                                val restored = cur.tracks.toMutableList()
                                for ((idx, removedTrack) in removedEntries) {
                                    restored.add(idx.coerceIn(0, restored.size), removedTrack)
                                }
                                state.copy(
                                    selectedContainer = cur.copy(
                                        tracks = restored,
                                        subtitle = if (restored.size == 1) "1 track" else "${restored.size} tracks",
                                    ),
                                )
                            }
                        }
                        showNotice(err.localizedMessage ?: "Failed to remove track from playlist", isError = true)
                    },
                )
            } finally {
                _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    private suspend fun syncAndRefreshPlaylists(reloadContainerPlaylistId: String? = null) {
        val core = SoulbeetCoreProvider.getOrNull()
        if (core != null && !core.isOfflineOnly()) {
            pushWeatherCoordinatesToCore(core, _uiState.value.config)
            withContext(Dispatchers.IO) {
                runCatching { core.syncNow(forceFull = false) }
            }
        }
        refreshLibrarySnapshot()
        if (reloadContainerPlaylistId != null &&
            _uiState.value.selectedContainer?.id == reloadContainerPlaylistId &&
            core != null
        ) {
            val expectedGen = containerDetailGeneration.get()
            val refreshedTracks = withContext(Dispatchers.IO) {
                runCatching { core.listTracksByPlaylist(reloadContainerPlaylistId) }.getOrNull()
            }
            if (refreshedTracks != null && containerDetailGeneration.get() == expectedGen) {
                _uiState.update { state ->
                    if (containerDetailGeneration.get() != expectedGen) return@update state
                    val cur = state.selectedContainer ?: return@update state
                    if (cur.id != reloadContainerPlaylistId) return@update state
                    state.copy(
                        selectedContainer = cur.copy(
                            tracks = refreshedTracks,
                            subtitle = if (refreshedTracks.size == 1) "1 track" else "${refreshedTracks.size} tracks",
                        ),
                    )
                }
            }
        }
    }

    // =========================================================================
    // Synced Lyrics & Multi-Device Connect
    // =========================================================================

    fun fetchCurrentTrackLyrics() {
        val pb = _uiState.value.effectivePlayback
        val songId = pb.currentTrackId ?: return
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            _uiState.update {
                it.copy(
                    isFetchingLyrics = false,
                    lyricsError = "Go online to fetch synced lyrics",
                )
            }
            return
        }
        val fetchId = ++lyricsFetchSeq
        lyricsJob?.cancel()
        _uiState.update { it.copy(isFetchingLyrics = true, lyricsError = null) }
        lyricsJob = viewModelScope.launch {
            try {
                apiClient.fetchLyrics(cfg, songId, pb.artist, pb.title).fold(
                    onSuccess = { data ->
                        if (lyricsFetchSeq != fetchId || _uiState.value.effectivePlayback.currentTrackId != songId) return@fold
                        _uiState.update {
                            it.copy(
                                lyricsData = data,
                                lyricsFetched = true,
                                lyricsError = if (data == null || data.lines.isEmpty()) {
                                    "No lyrics found for this track"
                                } else {
                                    null
                                },
                            )
                        }
                    },
                    onFailure = { err ->
                        if (lyricsFetchSeq != fetchId || _uiState.value.effectivePlayback.currentTrackId != songId) return@fold
                        _uiState.update {
                            it.copy(
                                lyricsFetched = true,
                                lyricsError = err.localizedMessage ?: "Failed to load lyrics",
                            )
                        }
                    },
                )
            } finally {
                if (lyricsFetchSeq == fetchId) {
                    _uiState.update { it.copy(isFetchingLyrics = false) }
                }
            }
        }
    }

    /**
     * Enters Remote Control Mode for [deviceId] without interrupting playback on that device.
     */
    fun selectRemoteDeviceToControl(deviceId: String) {
        val selfId = _uiState.value.config.deviceId
        if (deviceId.isBlank() || deviceId == selfId) {
            switchToLocalControl()
            return
        }
        val device = _uiState.value.connectState?.devices?.firstOrNull { it.deviceId == deviceId }
        if (device == null) return
        if (_uiState.value.playback.isPlaying) {
            mediaBridge.pause()
        }
        setControlledDeviceInternal(deviceId, clearDismissed = true)
        _uiState.update { it.copy(showConnectSheet = false) }
        showNotice("Controlling ${device.name}")
    }

    /**
     * Returns UI controls to local Android playback without interrupting any remote device.
     */
    fun switchToLocalControl() {
        val activeRemoteId = _uiState.value.connectState?.activeDeviceId
            ?.takeIf { it != _uiState.value.config.deviceId }
        userDismissedRemoteAutoForDeviceId = activeRemoteId ?: _controlledDeviceId.value
        setControlledDeviceInternal(null, clearDismissed = false)
        _uiState.update { it.copy(showConnectSheet = false) }
    }

    /**
     * Claims active playback on this phone (pausing any other active device and transferring its
     * queue here) and switches controls back to local mode.
     */
    fun claimActiveConnectDevice() {
        val activeRemoteId = _uiState.value.connectState?.activeDeviceId
            ?.takeIf { it != _uiState.value.config.deviceId }
        userDismissedRemoteAutoForDeviceId = activeRemoteId ?: _controlledDeviceId.value
        setControlledDeviceInternal(null, clearDismissed = false)
        _uiState.update { it.copy(showConnectSheet = false) }
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            runCatching { core.connectClaimActive() }
                .onSuccess {
                    withContext(Dispatchers.Main) {
                        showNotice("Playing on this phone")
                    }
                }
                .onFailure { err ->
                    withContext(Dispatchers.Main) {
                        showNotice(err.localizedMessage ?: "Could not claim playback", isError = true)
                    }
                }
        }
    }

    /**
     * Transfers playback atomically to [targetDeviceId] and enters Remote Control Mode for
     * [targetDeviceId]. When already in Remote Control Mode, transfers the controlled remote
     * device's interpolated snapshot instead of stale local ExoPlayer state; when transferring
     * from local phone playback, pauses local ExoPlayer only after the transfer send succeeds.
     */
    fun transferPlaybackToDevice(targetDeviceId: String) {
        val state = _uiState.value
        val selfId = state.config.deviceId
        if (targetDeviceId.isBlank() || targetDeviceId == selfId) {
            claimActiveConnectDevice()
            return
        }
        if (state.isRemoteControlling && state.controlledDeviceId == targetDeviceId) {
            _uiState.update { it.copy(showConnectSheet = false) }
            return
        }
        val targetName = state.connectState?.devices
            ?.firstOrNull { it.deviceId == targetDeviceId }?.name ?: "remote device"
        val source = resolveTransferPlaybackSource(
            isRemoteControlling = state.isRemoteControlling,
            controlledSnapshot = state.controlledSnapshot,
            receivedAtWallMs = remoteSnapshotReceivedWallMs,
            optimisticRemoteSeek = optimisticRemoteSeek,
            buildLocalSnapshot = {
                val localPb = state.playback
                val localPosMs = resolveLocalPlaybackPositionMs(
                    bridgeConnected = mediaBridge.isConnected.value,
                    bridgePositionMs = mediaBridge.playbackPositionMs.value,
                    repositoryPositionMs = localPb.positionMs,
                )
                connectController.buildLocalPlaybackSnapshot(localPb, localPosMs)
            },
        )
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            executeConnectTransfer(
                core = core,
                targetDeviceId = targetDeviceId,
                source = source,
                pauseLocalPlayback = {
                    withContext(Dispatchers.Main) {
                        mediaBridge.pause()
                    }
                },
                onConnectStateRefreshed = { st ->
                    connectController.updateCachedConnectState(st)
                },
            ).onSuccess {
                withContext(Dispatchers.Main) {
                    setControlledDeviceInternal(targetDeviceId, clearDismissed = true)
                    _uiState.update { it.copy(showConnectSheet = false) }
                    showNotice("Playing on $targetName")
                }
            }.onFailure { err ->
                withContext(Dispatchers.Main) {
                    showNotice(err.localizedMessage ?: "Transfer failed", isError = true)
                }
            }
        }
    }

    /**
     * Persists the updated device name in [AppPreferencesStore] and broadcasts it over Soulbeet
     * Connect so sibling devices update immediately.
     */
    fun renameConnectDevice(newName: String) {
        val trimmed = newName.trim()
        if (trimmed.isEmpty()) {
            showNotice("Device name cannot be empty", isError = true)
            return
        }
        viewModelScope.launch {
            val savedName = withContext(Dispatchers.IO) { prefsStore.setDeviceName(trimmed) }
            val core = SoulbeetCoreProvider.getOrNull()
            if (core != null && !core.isOfflineOnly()) {
                withContext(Dispatchers.IO) {
                    runCatching { core.connectRenameDevice(savedName) }
                        .onFailure { err ->
                            android.util.Log.w("SoulbeetConnect", "Failed to rename Connect device", err)
                        }
                    runCatching { core.connectState() }.getOrNull()?.let { st ->
                        connectController.updateCachedConnectState(st)
                    }
                }
            }
            showNotice("Renamed device to \"$savedName\"")
        }
    }

    private fun sendRemoteCommand(
        command: FfiConnectCommand,
        successNotice: String? = null,
        targetOverride: String? = null,
    ): Boolean {
        val targetId = targetOverride ?: _controlledDeviceId.value ?: return false
        if (targetOverride == null && !_uiState.value.isRemoteControlling) return false
        val deviceName = _uiState.value.connectState?.devices
            ?.firstOrNull { it.deviceId == targetId }?.name ?: "remote device"
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            runCatching { core.connectSendCommand(targetId, command) }
                .onSuccess {
                    if (successNotice != null) {
                        withContext(Dispatchers.Main) {
                            showNotice(successNotice.replace("{device}", deviceName))
                        }
                    }
                }
                .onFailure { err ->
                    withContext(Dispatchers.Main) {
                        showNotice(err.localizedMessage ?: "Remote command failed", isError = true)
                    }
                }
        }
        return true
    }

    private fun sendRemoteLoadQueue(
        songIds: List<String>,
        startIndex: Int,
        targetOverride: String? = null,
        shuffle: Boolean? = null,
    ): Boolean {
        if (songIds.isEmpty()) return false
        val targetId = targetOverride ?: _controlledDeviceId.value ?: return false
        if (targetOverride == null && !_uiState.value.isRemoteControlling) return false
        val safeIdx = startIndex.coerceIn(0, songIds.lastIndex)
        val deviceName = _uiState.value.connectState?.devices
            ?.firstOrNull { it.deviceId == targetId }?.name ?: "remote device"
        val loadCommand = FfiConnectCommand.LoadQueue(
            songIds = songIds,
            startIndex = safeIdx.toUInt(),
            startPositionMs = 0uL,
            autoplay = true,
        )
        viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            if (shuffle != null) {
                runCatching { core.connectSendCommand(targetId, FfiConnectCommand.SetShuffle(shuffle)) }
            }
            runCatching { core.connectSendCommand(targetId, loadCommand) }
                .onSuccess {
                    withContext(Dispatchers.Main) {
                        showNotice("Playing on $deviceName")
                    }
                }
                .onFailure { err ->
                    withContext(Dispatchers.Main) {
                        showNotice(err.localizedMessage ?: "Remote command failed", isError = true)
                    }
                }
        }
        return true
    }

    internal fun onConnectStateUpdated(state: FfiConnectState?) {
        val selfId = _uiState.value.config.deviceId
        val localIsPlaying = _uiState.value.playback.isPlaying
        if (state?.activeDeviceId == null || state.activeDeviceId == selfId) {
            userDismissedRemoteAutoForDeviceId = null
        }

        val prevControlled = _controlledDeviceId.value
        val prevEffectiveTrackId = _uiState.value.effectivePlayback.currentTrackId
        val nextControlled = resolveRemoteControlTarget(
            connectState = state,
            selfDeviceId = selfId,
            currentControlledId = prevControlled,
            localIsPlaying = localIsPlaying,
            dismissedDeviceId = userDismissedRemoteAutoForDeviceId,
        )

        val nextSnap = nextControlled?.let { id ->
            state?.snapshots?.get(id) ?: state?.devices?.firstOrNull { it.deviceId == id }?.snapshot
        }
        val snapKey = nextSnap?.let {
            "${nextControlled}:${it.songId}:${it.isPlaying}:${it.positionMs}:${it.updatedAtMs}:${it.updatedAtUnix}:${it.endless}"
        }
        val snapshotChanged = snapKey != lastRemoteSnapshotKey
        if (snapshotChanged) {
            lastRemoteSnapshotKey = snapKey
            remoteSnapshotReceivedWallMs = if (nextSnap != null) System.currentTimeMillis() else null
            optimisticRemoteSeek = null
        }

        if (nextControlled != prevControlled) {
            _controlledDeviceId.value = nextControlled
            SoulbeetMediaRepository.shared.setRemoteControlling(nextControlled != null)
        }

        _uiState.update { cur ->
            val clearOptimistic = snapshotChanged || nextControlled != prevControlled
            cur.copy(
                connectState = state,
                controlledDeviceId = nextControlled,
                isConnectingConnectWs = if (state?.connected == true) false else cur.isConnectingConnectWs,
                optimisticRemoteVolume = if (clearOptimistic) null else cur.optimisticRemoteVolume,
                optimisticRemoteMuted = if (clearOptimistic) null else cur.optimisticRemoteMuted,
                optimisticRemoteEndless = if (clearOptimistic) null else cur.optimisticRemoteEndless,
                remoteTrackDetails = if (nextControlled == null) null else cur.remoteTrackDetails,
                remoteDiscoveryInfo = if (nextControlled == null) null else cur.remoteDiscoveryInfo,
                remoteQueueTracks = if (nextControlled == null) emptyList() else cur.remoteQueueTracks,
            )
        }

        val newEffectiveTrackId = _uiState.value.effectivePlayback.currentTrackId
        if (newEffectiveTrackId != prevEffectiveTrackId) {
            resetLyricsForEffectiveTrackChange()
        }

        if (nextControlled != null) {
            remoteSnapshotHydrator.onSnapshotUpdate(
                controlledDeviceId = nextControlled,
                snapshot = nextSnap,
                force = nextControlled != prevControlled,
            )
        } else {
            remoteSnapshotHydrator.clear(clearUiState = false)
        }
        updateRemotePositionTicker()
    }

    private fun setControlledDeviceInternal(deviceId: String?, clearDismissed: Boolean) {
        if (clearDismissed) {
            userDismissedRemoteAutoForDeviceId = null
        }
        val prevControlled = _controlledDeviceId.value
        val prevEffectiveTrackId = _uiState.value.effectivePlayback.currentTrackId
        _controlledDeviceId.value = deviceId
        SoulbeetMediaRepository.shared.setRemoteControlling(deviceId != null)
        optimisticRemoteSeek = null
        lastRemoteSnapshotKey = null
        remoteSnapshotReceivedWallMs = if (deviceId != null) System.currentTimeMillis() else null

        val switchedDevice = deviceId != prevControlled
        if (switchedDevice) {
            remoteSnapshotHydrator.clear(clearUiState = false)
        }

        _uiState.update { cur ->
            cur.copy(
                controlledDeviceId = deviceId,
                optimisticRemoteVolume = null,
                optimisticRemoteMuted = null,
                optimisticRemoteEndless = null,
                remoteTrackDetails = if (deviceId == null || switchedDevice) null else cur.remoteTrackDetails,
                remoteDiscoveryInfo = if (deviceId == null || switchedDevice) null else cur.remoteDiscoveryInfo,
                remoteQueueTracks = if (deviceId == null || switchedDevice) emptyList() else cur.remoteQueueTracks,
            )
        }

        val newEffectiveTrackId = _uiState.value.effectivePlayback.currentTrackId
        if (switchedDevice || newEffectiveTrackId != prevEffectiveTrackId) {
            if (newEffectiveTrackId != prevEffectiveTrackId) {
                resetLyricsForEffectiveTrackChange()
            }
            if (deviceId != null) {
                remoteSnapshotHydrator.onSnapshotUpdate(
                    controlledDeviceId = deviceId,
                    snapshot = _uiState.value.controlledSnapshot,
                    force = true,
                )
            } else {
                remoteSnapshotHydrator.clear(clearUiState = false)
                _effectivePlaybackPositionMs.value = mediaBridge.playbackPositionMs.value
            }
            updateRemotePositionTicker()
        }
    }

    private fun resetLyricsForEffectiveTrackChange() {
        lyricsFetchSeq++
        lyricsJob?.cancel()
        lyricsJob = null
        val shouldRefetch = _uiState.value.showLyricsPanel &&
            _uiState.value.effectivePlayback.currentTrackId != null
        _uiState.update {
            it.copy(
                lyricsData = null,
                lyricsFetched = false,
                lyricsError = null,
                isFetchingLyrics = false,
            )
        }
        if (shouldRefetch) {
            fetchCurrentTrackLyrics()
        }
    }

    private fun updateRemotePositionTicker() {
        remotePositionTickerJob?.cancel()
        remotePositionTickerJob = null

        val controlledId = _controlledDeviceId.value
        if (controlledId == null) {
            _effectivePlaybackPositionMs.value = mediaBridge.playbackPositionMs.value
            return
        }
        val snap = _uiState.value.controlledSnapshot
        if (snap == null) {
            _effectivePlaybackPositionMs.value = 0L
            return
        }

        fun computeNow(): Long {
            val now = System.currentTimeMillis()
            val opt = optimisticRemoteSeek
            if (opt != null && now - opt.second < 1_500L) {
                return if (snap.isPlaying) {
                    val elapsed = (now - opt.second).coerceAtLeast(0L)
                    val dur = snap.durationMs.toLong().coerceAtLeast(0L)
                    if (dur > 0L) (opt.first + elapsed).coerceAtMost(dur) else opt.first + elapsed
                } else {
                    opt.first
                }
            }
            return interpolateSnapshotPositionMs(
                snapshot = snap,
                nowMs = now,
                receivedAtWallMs = remoteSnapshotReceivedWallMs,
            )
        }

        _effectivePlaybackPositionMs.value = computeNow()
        if (!snap.isPlaying) return

        remotePositionTickerJob = viewModelScope.launch {
            while (isActive && _controlledDeviceId.value == controlledId) {
                delay(250L)
                val latest = _uiState.value.controlledSnapshot ?: break
                if (!latest.isPlaying) {
                    _effectivePlaybackPositionMs.value = interpolateSnapshotPositionMs(
                        snapshot = latest,
                        nowMs = System.currentTimeMillis(),
                        receivedAtWallMs = remoteSnapshotReceivedWallMs,
                    )
                    break
                }
                val now = System.currentTimeMillis()
                val opt = optimisticRemoteSeek
                val pos = if (opt != null && now - opt.second < 1_500L) {
                    val elapsed = (now - opt.second).coerceAtLeast(0L)
                    val dur = latest.durationMs.toLong().coerceAtLeast(0L)
                    if (dur > 0L) (opt.first + elapsed).coerceAtMost(dur) else opt.first + elapsed
                } else {
                    interpolateSnapshotPositionMs(
                        snapshot = latest,
                        nowMs = now,
                        receivedAtWallMs = remoteSnapshotReceivedWallMs,
                    )
                }
                _effectivePlaybackPositionMs.value = pos
            }
        }
    }

    // =========================================================================
    // Internal Data Loaders & CoreEventListener Delegation
    // =========================================================================

    private fun attachCoreListener(core: CoreClient) {
        connectController.attachCore(core)
    }

    private fun onRevisionsSync(serverEpoch: String, revisions: FfiDomainRevisions) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        val prevEpoch = lastServerEpoch
        val prevRevs = appliedRevisions
        if (prevEpoch == null || prevRevs == null) {
            // Initial connect: record baseline without duplicating boot fetches.
            lastServerEpoch = serverEpoch
            appliedRevisions = revisions
            return
        }
        lastServerEpoch = serverEpoch
        appliedRevisions = revisions
        if (prevEpoch != serverEpoch) {
            // Server restarted while disconnected: silently revalidate all domains once.
            scheduleCoreDomainSync()
            scheduleMixesDomainRefresh(alsoSyncCore = false)
            return
        }
        val needsCoreSync = revisions.library > prevRevs.library ||
            revisions.playlists > prevRevs.playlists ||
            revisions.curation > prevRevs.curation ||
            revisions.settings > prevRevs.settings
        val mixesAdvanced = revisions.mixes > prevRevs.mixes ||
            revisions.discovery > prevRevs.discovery
        if (needsCoreSync) {
            scheduleCoreDomainSync()
        }
        if (mixesAdvanced) {
            scheduleMixesDomainRefresh(alsoSyncCore = !needsCoreSync)
        }
    }

    private fun onDomainChanged(
        domain: String,
        rev: ULong,
        curationPatch: FfiCurationPatch?,
    ) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        val currentRev = appliedRevisions?.let { cur ->
            when (domain) {
                "library" -> cur.library
                "playlists" -> cur.playlists
                "curation" -> cur.curation
                "mixes" -> cur.mixes
                "discovery" -> cur.discovery
                "settings" -> cur.settings
                else -> null
            }
        }
        if (currentRev != null && rev <= currentRev) {
            return
        }
        if (curationPatch != null) {
            applyRemoteCurationPatch(curationPatch)
        }
        appliedRevisions = appliedRevisions?.let { cur ->
            when (domain) {
                "library" -> cur.copy(library = rev)
                "playlists" -> cur.copy(playlists = rev)
                "curation" -> cur.copy(curation = rev)
                "mixes" -> cur.copy(mixes = rev)
                "discovery" -> cur.copy(discovery = rev)
                "settings" -> cur.copy(settings = rev)
                else -> cur
            }
        }
        when (domain) {
            "library", "playlists", "curation", "settings" -> scheduleCoreDomainSync()
            "mixes", "discovery" -> scheduleMixesDomainRefresh(alsoSyncCore = true)
        }
    }

    internal fun applyRemoteCurationPatch(patch: FfiCurationPatch) {
        val songId = patch.songId.trim()
        if (songId.isEmpty()) return
        val patchStarred = patch.starred
        val patchRating = patch.rating?.toInt()?.coerceIn(0, 5)
        val removedFromDiscovery = patch.kept == true || patch.dropped == true
        if (removedFromDiscovery) {
            hiddenTriageIds.update { it + songId }
        }
        if (patch.dropped == true) {
            // Audio-safe cross-device drop cleanup: remove all non-current/upcoming occurrences
            // from the local queue (keeping active playback uninterrupted) and purge local SQLite
            // track + sonic rows so offline Endless never recommends a remotely dropped track.
            removeUpcomingTrackFromQueueAction(songId)
            viewModelScope.launch(ioDispatcher) {
                coreClientProvider()?.let { core ->
                    runCatching { core.deleteTracksLocal(listOf(songId)) }
                }
            }
        }
        // Patch active/remote track badges and library track rows in-place.
        val patchRatingLong = patchRating?.toLong()
        _uiState.update { state ->
            val updatedCurrent = state.currentTrackDetails?.let { t ->
                if (t.id == songId) {
                    t.copy(
                        starred = patchStarred ?: t.starred,
                        userRating = patchRatingLong ?: t.userRating,
                    )
                } else {
                    t
                }
            }
            val updatedRemote = state.remoteTrackDetails?.let { t ->
                if (t.id == songId) {
                    t.copy(
                        starred = patchStarred ?: t.starred,
                        userRating = patchRatingLong ?: t.userRating,
                    )
                } else {
                    t
                }
            }
            val updatedLibraryTracks = if (patch.dropped == true) {
                state.libraryTracks.filterNot { it.id == songId }
            } else if (patchStarred != null || patchRatingLong != null) {
                state.libraryTracks.map { t ->
                    if (t.id == songId) {
                        t.copy(
                            starred = patchStarred ?: t.starred,
                            userRating = patchRatingLong ?: t.userRating,
                        )
                    } else {
                        t
                    }
                }
            } else {
                state.libraryTracks
            }
            val updatedStarredTracks = if (patch.dropped == true || patchStarred == false) {
                state.starredTracks.filterNot { it.id == songId }
            } else {
                state.starredTracks
            }
            val updatedRecentTracks = if (patch.dropped == true) {
                state.recentTracks.filterNot { it.id == songId }
            } else {
                state.recentTracks
            }
            val updatedOfflineTracks = if (patch.dropped == true) {
                state.offlineTracks.filterNot { it.id == songId }
            } else {
                state.offlineTracks
            }
            val updatedOfflineIds = if (patch.dropped == true) {
                state.offlineTrackIds - songId
            } else {
                state.offlineTrackIds
            }
            val updatedTriageDeck = if (removedFromDiscovery) {
                state.triageDeck.filterNot { it.discovery.songId == songId }
            } else {
                state.triageDeck
            }
            val updatedSelectedContainer = if (patch.dropped == true) {
                state.selectedContainer?.let { container ->
                    container.copy(
                        tracks = container.tracks.filterNot { it.id == songId },
                    )
                }
            } else {
                state.selectedContainer
            }
            state.copy(
                currentTrackDetails = updatedCurrent,
                remoteTrackDetails = updatedRemote,
                libraryTracks = updatedLibraryTracks,
                starredTracks = updatedStarredTracks,
                recentTracks = updatedRecentTracks,
                offlineTracks = updatedOfflineTracks,
                offlineTrackIds = updatedOfflineIds,
                triageDeck = updatedTriageDeck,
                selectedContainer = updatedSelectedContainer,
            )
        }
    }

    /**
     * Single coalesced debounced runner for `core.syncNow(false)` across all reactive domain
     * triggers so parallel domain invalidations never stack behind `sync_lock` or redundantly
     * invoke `refreshLibrarySnapshot()` (`syncNow` already emits `SyncCompleted`).
     */
    private fun scheduleCoreDomainSync(delayMs: Long = 350L) {
        val mySessionGen = sessionGen.get()
        coreDomainSyncJob?.cancel()
        coreDomainSyncJob = viewModelScope.launch {
            delay(delayMs)
            if (sessionGen.get() != mySessionGen) return@launch
            val cfg = _uiState.value.config
            if (!cfg.isConfigured || cfg.offlineOnly) return@launch
            val activeCore = SoulbeetCoreProvider.getOrNull() ?: return@launch
            if (activeCore.isOfflineOnly()) return@launch
            pushWeatherCoordinatesToCore(activeCore, cfg)
            withContext(Dispatchers.IO) {
                runCatching { activeCore.syncNow(forceFull = false) }
            }
        }
    }

    private fun scheduleMixesDomainRefresh(alsoSyncCore: Boolean) {
        val mySessionGen = sessionGen.get()
        mixesDomainSyncJob?.cancel()
        mixesDomainSyncJob = viewModelScope.launch {
            delay(350L)
            if (sessionGen.get() != mySessionGen) return@launch
            val cfg = _uiState.value.config
            if (!cfg.isConfigured || cfg.offlineOnly) return@launch
            refreshRemoteDiscoveryData(cfg)
            if (alsoSyncCore) {
                scheduleCoreDomainSync(delayMs = 0L)
            }
        }
    }

    private fun scheduleMixesBoundaryTimer(validUntilMs: Long?, overrideDelayMs: Long? = null) {
        mixesBoundaryTimerJob?.cancel()
        mixesBoundaryTimerJob = null
        if (validUntilMs == null && overrideDelayMs == null) return
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        val mySessionGen = sessionGen.get()
        val delayMs = (overrideDelayMs ?: ((validUntilMs!! - System.currentTimeMillis()) + 2_000L))
            .coerceIn(60_000L, 6L * 3_600_000L)
        mixesBoundaryTimerJob = viewModelScope.launch {
            delay(delayMs)
            if (sessionGen.get() != mySessionGen) return@launch
            val latestCfg = _uiState.value.config
            if (!latestCfg.isConfigured || latestCfg.offlineOnly) return@launch
            refreshRemoteDiscoveryData(latestCfg)
            scheduleCoreDomainSync(delayMs = 0L)
        }
    }

    private fun onTransferImportedDebounced(title: String) {
        viewModelScope.launch {
            pendingImportedTitles.add(title)
            transferSyncJob?.cancel()
            transferSyncJob = viewModelScope.launch {
                delay(1500L)
                scheduleCoreDomainSync(delayMs = 0L)
                val imported = pendingImportedTitles.toList()
                pendingImportedTitles.clear()
                if (imported.isNotEmpty()) {
                    val notice = when {
                        imported.size > 1 -> "Added ${imported.size} tracks to your library"
                        imported[0].isNotBlank() -> "Added \"${imported[0].trim()}\" to your library"
                        else -> "Added to your library"
                    }
                    showNotice(notice)
                }
            }
        }
    }

    private fun warmCoverArtInBackground(core: CoreClient, maxItems: UInt = 40u) {
        if (core.isOfflineOnly() || _uiState.value.config.offlineOnly) return
        if (coverArtWarmJob?.isActive == true) return
        coverArtWarmJob = viewModelScope.launch(Dispatchers.IO) {
            try {
                core.warmCoverArtCache(maxItems = maxItems, size = 512u)
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // Best-effort background cover art warming after foreground sync.
            }
        }
    }

    private fun launchConnectWsDial(
        core: CoreClient,
        force: Boolean = false,
    ) {
        connectController.launchConnectWsDial(core, _uiState.value.config, force = force)
    }

    private fun launchTransfersWsDial(
        core: CoreClient,
        force: Boolean = false,
        notifyOnFailure: Boolean = false,
    ) {
        connectController.launchTransfersWsDial(
            core = core,
            cfg = _uiState.value.config,
            force = force,
            notifyOnFailure = notifyOnFailure,
        )
    }

    private fun connectWsIfOnline(
        core: CoreClient,
        cfg: PersistedAppConfig = _uiState.value.config,
        force: Boolean = false,
    ) {
        connectController.connectWsIfOnline(core, cfg, force = force)
    }

    private suspend fun refreshLibrarySnapshot(refreshTracks: Boolean = true) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        val gen = librarySnapshotGen.incrementAndGet()
        val hidden = hiddenTriageIds.value

        withContext(Dispatchers.IO) {
            val playlists = runCatching { core.listPlaylists() }.getOrDefault(emptyList())
            val artists = runCatching { core.listArtists() }.getOrDefault(emptyList())
            val albums = runCatching { core.listAlbums(null) }.getOrDefault(emptyList())
            val starred = runCatching { core.listStarredTracks() }.getOrDefault(emptyList())
            val discovery = runCatching { core.listDiscoveryTriage(pendingOnly = true) }
                .getOrDefault(emptyList())
            val offlineEntries = runCatching { core.listOfflineTracks() }.getOrDefault(emptyList())
            val offlineIds = offlineEntries.mapTo(HashSet()) { it.trackId }
            val offlineTrackObjs = if (offlineIds.isNotEmpty()) {
                runCatching { core.getTracksByIds(offlineEntries.map { it.trackId }) }
                    .getOrDefault(emptyList())
            } else {
                emptyList()
            }
            val pins = runCatching { core.listPinnedTargets() }.getOrDefault(emptyList())
            val cacheStats = runCatching { core.cacheStats() }.getOrNull()
            val outboxSummary = runCatching { core.outboxSummary() }.getOrNull()

            val triageSongIds = discovery
                .filterNot { it.isSeasonalDiscoveryTrack() }
                .mapNotNull { it.songId }
            val triageTrackMap = if (triageSongIds.isNotEmpty()) {
                runCatching { core.getTracksByIds(triageSongIds) }
                    .getOrDefault(emptyList())
                    .associateBy { it.id }
            } else {
                emptyMap()
            }
            val deck = buildDiscoveryTriageDeck(
                discovery = discovery,
                hidden = hidden,
                triageTrackMap = triageTrackMap,
                offlineIds = offlineIds,
            )

            val userPlaylists = playlists.filter { it.kind == "user" }
            val quickItems = buildList {
                for (pl in userPlaylists.take(4)) {
                    val pinned = pins.any { it.target == FfiPinTarget.Playlist(pl.id) }
                    add(
                        QuickResumeItem(
                            id = "pl:${pl.id}",
                            title = pl.name,
                            subtitle = "${pl.songCount} tracks",
                            coverArtId = pl.coverArtId,
                            isOfflineReady = pinned,
                            containerMediaId = "${AutoBrowseTree.PREFIX_PLAYLIST}${pl.id}",
                            isPlaylist = true,
                            playlistSlug = pl.slug,
                            playlistKind = pl.kind,
                        ),
                    )
                }
                for (al in albums.take(6 - size)) {
                    val pinned = pins.any { it.target == FfiPinTarget.Album(al.id) }
                    add(
                        QuickResumeItem(
                            id = "al:${al.id}",
                            title = al.name,
                            subtitle = al.artistName,
                            coverArtId = al.coverArtId,
                            isOfflineReady = pinned,
                            containerMediaId = "${AutoBrowseTree.PREFIX_ALBUM}${al.id}",
                        ),
                    )
                }
            }.take(6)

            val recent = (starred.take(8) + offlineTrackObjs.take(8))
                .distinctBy { it.id }
                .take(12)

            val trackSnap = _uiState.value
            val shouldRefreshTracks = refreshTracks &&
                !trackSnap.libraryTracksLoading &&
                (trackSnap.libraryCategory == LibraryCategory.TRACKS || trackSnap.libraryTracks.isNotEmpty())
            val tracksGenBefore = libraryTracksGen.get()
            val refreshedTracks: Triple<List<FfiTrack>, Long, Int>? = if (shouldRefreshTracks) {
                val targetWindow = maxOf(trackSnap.libraryTracksNextOffset, trackSnap.libraryTracks.size)
                    .coerceIn(100, 2000)
                runCatching {
                    val query = trackSnap.libraryTrackQuery.trim().takeIf { it.isNotEmpty() }
                    val collected = ArrayList<FfiTrack>()
                    val seen = HashSet<String>()
                    var offset = 0
                    var total = 0L
                    while (offset < targetWindow) {
                        val remaining = targetWindow - offset
                        val pageLimit = remaining.coerceAtMost(500).toUInt()
                        val page = core.listTracks(
                            query = query,
                            sort = trackSnap.libraryTrackSort,
                            ascending = trackSnap.libraryTrackSortAsc,
                            offlineOnly = trackSnap.config.offlineOnly,
                            starredOnly = false,
                            limit = pageLimit,
                            offset = offset.toUInt(),
                        )
                        total = page.totalCount.toLong()
                        if (page.tracks.isEmpty()) break
                        for (track in page.tracks) {
                            if (seen.add(track.id)) {
                                collected.add(track)
                            }
                        }
                        offset += page.tracks.size
                        if (offset.toLong() >= total || page.tracks.size < pageLimit.toInt()) {
                            break
                        }
                    }
                    Triple(collected.toList(), total, offset)
                }.getOrNull()
            } else {
                null
            }

            if (librarySnapshotGen.get() != gen) return@withContext

            _uiState.update { state ->
                if (librarySnapshotGen.get() != gen) return@update state
                val mergedPins = buildList {
                    for (pin in pins) {
                        if (pin.target !in state.unpinningTargets) {
                            add(pin)
                        }
                    }
                    val existing = mapTo(HashSet()) { it.target }
                    val nowSecs = System.currentTimeMillis() / 1000L
                    for (activeTarget in state.pinningTargets.keys) {
                        if (activeTarget !in existing && activeTarget !in state.unpinningTargets) {
                            add(FfiPinState(target = activeTarget, pinnedAt = nowSecs))
                        }
                    }
                }
                val nextContainer = state.selectedContainer?.let { cur ->
                    val target = cur.pinTarget
                    if (target != null &&
                        !state.pinningTargets.containsKey(target) &&
                        target !in state.unpinningTargets
                    ) {
                        cur.copy(isPinned = mergedPins.any { it.target == target })
                    } else {
                        cur
                    }
                }
                val tracksToApply = refreshedTracks?.takeIf {
                    !state.libraryTracksLoading && libraryTracksGen.get() == tracksGenBefore
                }
                val applyTracks = tracksToApply != null
                val updatedTracks = tracksToApply?.first ?: state.libraryTracks
                val updatedTotal = tracksToApply?.second ?: state.libraryTracksTotal
                val updatedNextOffset = tracksToApply?.third ?: state.libraryTracksNextOffset
                val updatedHasMore = if (applyTracks) {
                    updatedTracks.isNotEmpty() && updatedNextOffset.toLong() < updatedTotal
                } else {
                    state.libraryTracksHasMore
                }
                state.copy(
                    hasLoadedLibrarySnapshot = true,
                    quickResume = quickItems,
                    playlists = playlists,
                    artists = artists,
                    albums = albums,
                    libraryTracks = updatedTracks,
                    libraryTracksTotal = updatedTotal,
                    libraryTracksNextOffset = updatedNextOffset,
                    libraryTracksHasMore = updatedHasMore,
                    libraryTracksError = if (applyTracks) null else state.libraryTracksError,
                    starredTracks = starred,
                    discoveryTracks = discovery,
                    triageDeck = deck,
                    offlineTrackIds = offlineIds,
                    offlineTracks = offlineTrackObjs,
                    pinnedTargets = mergedPins,
                    selectedContainer = nextContainer,
                    cacheStats = cacheStats,
                    outboxSummary = outboxSummary,
                    recentTracks = recent,
                )
            }
        }
    }

    private suspend fun refreshOutboxAndCacheStats() {
        val core = SoulbeetCoreProvider.getOrNull() ?: return
        withContext(Dispatchers.IO) {
            val cacheStats = runCatching { core.cacheStats() }.getOrNull()
            val outbox = runCatching { core.outboxSummary() }.getOrNull()
            _uiState.update { it.copy(cacheStats = cacheStats, outboxSummary = outbox) }
        }
    }

    private suspend fun pushWeatherCoordinatesToCore(
        core: CoreClient?,
        cfg: PersistedAppConfig = _uiState.value.config,
    ) {
        val activeCore = core ?: return
        if (!cfg.isConfigured || !cfg.liveWeatherLocationEnabled) {
            runCatching { activeCore.setWeatherCoordinates(null, null) }
            return
        }
        if (!CoarseLocationProvider.hasCoarseLocationPermission(appContext)) {
            runCatching { activeCore.setWeatherCoordinates(null, null) }
            return
        }
        val mySessionGen = sessionGen.get()
        val cached = withContext(Dispatchers.IO) {
            runCatching { CoarseLocationProvider.getCachedCoarseCoordinates(appContext) }.getOrNull()
        }
        val latestCfg = _uiState.value.config
        if (sessionGen.get() != mySessionGen || !latestCfg.isConfigured) {
            return
        }
        if (!latestCfg.liveWeatherLocationEnabled ||
            !CoarseLocationProvider.hasCoarseLocationPermission(appContext)
        ) {
            runCatching { activeCore.setWeatherCoordinates(null, null) }
            return
        }
        runCatching {
            activeCore.setWeatherCoordinates(cached?.lat, cached?.lon)
        }
    }

    private fun forceSyncCoreContextualMixesForAuto(
        explicitCoords: Pair<Double, Double>? = null,
    ) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        val mySessionGen = sessionGen.get()
        weatherMixesCoreSyncJob?.cancel()
        weatherMixesCoreSyncJob = viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val currentCfg = _uiState.value.config
            if (sessionGen.get() != mySessionGen ||
                !currentCfg.isConfigured ||
                currentCfg.offlineOnly ||
                core.isOfflineOnly()
            ) {
                return@launch
            }
            if (explicitCoords != null) {
                if (currentCfg.liveWeatherLocationEnabled &&
                    CoarseLocationProvider.hasCoarseLocationPermission(appContext)
                ) {
                    runCatching { core.setWeatherCoordinates(explicitCoords.first, explicitCoords.second) }
                } else {
                    runCatching { core.setWeatherCoordinates(null, null) }
                }
            } else {
                pushWeatherCoordinatesToCore(core, currentCfg)
            }
            val postCoordsCfg = _uiState.value.config
            if (sessionGen.get() != mySessionGen ||
                !postCoordsCfg.isConfigured ||
                postCoordsCfg.offlineOnly ||
                core.isOfflineOnly()
            ) {
                return@launch
            }
            val refreshed = withContext(Dispatchers.IO) {
                try {
                    core.syncContextualMixesIfStale(force = true)
                } catch (ce: CancellationException) {
                    throw ce
                } catch (_: Exception) {
                    false
                }
            }
            if (refreshed &&
                sessionGen.get() == mySessionGen &&
                _uiState.value.config.isConfigured
            ) {
                mediaRepository.notifyMixesSynced()
            }
        }
    }

    private fun refreshRemoteDiscoveryData(
        cfg: PersistedAppConfig = _uiState.value.config,
    ) {
        freshLocationMixesJob?.cancel()
        freshLocationMixesJob = null
        discoveryMetaJob?.cancel()
        discoveryMetaJob = null

        if (!cfg.isConfigured) {
            lastDiscoveryConfigKey = null
            stopDiscoveryProgressPolling()
            return
        }
        if (cfg.offlineOnly) {
            lastDiscoveryConfigKey = null
            stopDiscoveryProgressPolling()
            _uiState.update {
                it.copy(
                    hasLoadedDiscoveryMeta = true,
                    hasLoadedCultureProfile = true,
                )
            }
            return
        }

        val mixesGen = contextualMixesGen.incrementAndGet()
        val profileGen = cultureProfileGen.incrementAndGet()
        val mySessionGen = sessionGen.get()
        lastDiscoveryConfigKey = DiscoveryConfigKey.from(cfg)

        discoveryMetaJob = viewModelScope.launch {
            var locationPermissionOk = false
            val cachedLoc = if (cfg.liveWeatherLocationEnabled) {
                if (!CoarseLocationProvider.hasCoarseLocationPermission(appContext)) {
                    // Reconcile persisted flag if permission was revoked in Android Settings.
                    lastDiscoveryConfigKey = DiscoveryConfigKey.from(
                        cfg.copy(liveWeatherLocationEnabled = false),
                    )
                    prefsStore.setLiveWeatherLocationEnabled(false)
                    _uiState.update { state ->
                        state.copy(
                            config = state.config.copy(liveWeatherLocationEnabled = false),
                            liveWeatherLocationEnabled = false,
                        )
                    }
                    SoulbeetCoreProvider.getOrNull()?.let { core ->
                        runCatching { core.setWeatherCoordinates(null, null) }
                    }
                    null
                } else {
                    val coords = withContext(Dispatchers.IO) {
                        runCatching {
                            CoarseLocationProvider.getCachedCoarseCoordinates(appContext)
                        }.getOrNull()
                    }
                    val latestCfg = _uiState.value.config
                    if (sessionGen.get() != mySessionGen || !latestCfg.isConfigured) {
                        return@launch
                    }
                    if (latestCfg.liveWeatherLocationEnabled &&
                        CoarseLocationProvider.hasCoarseLocationPermission(appContext)
                    ) {
                        locationPermissionOk = true
                        SoulbeetCoreProvider.getOrNull()?.let { core ->
                            runCatching { core.setWeatherCoordinates(coords?.lat, coords?.lon) }
                        }
                        coords
                    } else {
                        SoulbeetCoreProvider.getOrNull()?.let { core ->
                            runCatching { core.setWeatherCoordinates(null, null) }
                        }
                        null
                    }
                }
            } else {
                SoulbeetCoreProvider.getOrNull()?.let { core ->
                    runCatching { core.setWeatherCoordinates(null, null) }
                }
                null
            }

            val hour = LocalTime.now().hour
            val weekday = SoulbeetApiClient.currentIsoWeekday()
            val dateKey = java.time.LocalDate.now().toString()
            val (mixesResult, profileResult) = coroutineScope {
                val mixesDeferred = async {
                    apiClient.fetchContextualMixes(
                        config = cfg,
                        localHour = hour,
                        localWeekday = weekday,
                        lat = cachedLoc?.lat,
                        lon = cachedLoc?.lon,
                    )
                }
                val profileDeferred = async {
                    apiClient.fetchCultureProfile(cfg)
                }
                mixesDeferred.await() to profileDeferred.await()
            }

            if (sessionGen.get() != mySessionGen || !_uiState.value.config.isConfigured) {
                return@launch
            }
            val mixesStillValid = contextualMixesGen.get() == mixesGen
            val profileStillValid = cultureProfileGen.get() == profileGen
            if (!mixesStillValid && !profileStillValid) return@launch

            val filteredMixes = if (mixesStillValid) {
                mixesResult.getOrNull()?.filterNot { it.kind == "seasonal" && it.trackCount == 0 && !it.isPreparing }
            } else {
                null
            }
            val fetchedProfile = if (profileStillValid) {
                profileResult.getOrNull()
            } else {
                null
            }
            val validUntilMs = filteredMixes?.mapNotNull { it.validUntilUnixMs }?.minOrNull()
            if (filteredMixes != null) {
                mixesBoundaryRetryAttempt = 0
                mixesValidUntilUnixMs = validUntilMs
                mixesLastLocalHour = hour
                mixesLastLocalWeekday = weekday
                mixesLastDateKey = dateKey
                scheduleMixesBoundaryTimer(validUntilMs)
            } else if (mixesStillValid && mixesResult.isFailure) {
                // Re-arm boundary refresh with bounded backoff (60s -> 120s -> 300s) on transient
                // network failure so the timer does not die permanently after wake.
                val backoffs = longArrayOf(60_000L, 120_000L, 300_000L)
                val retryMs = backoffs[mixesBoundaryRetryAttempt.coerceAtMost(backoffs.lastIndex)]
                mixesBoundaryRetryAttempt = (mixesBoundaryRetryAttempt + 1).coerceAtMost(backoffs.lastIndex)
                scheduleMixesBoundaryTimer(validUntilMs = mixesValidUntilUnixMs, overrideDelayMs = retryMs)
            }

            var mixDetailToReload: ContextualMixUi? = null
            _uiState.update { state ->
                mixDetailToReload = null
                if (sessionGen.get() != mySessionGen || !state.config.isConfigured) {
                    return@update state
                }
                val applyMixes = contextualMixesGen.get() == mixesGen
                val applyProfile = cultureProfileGen.get() == profileGen
                if (!applyMixes && !applyProfile) return@update state
                val nextMixes = if (applyMixes && filteredMixes != null && !sameDisplayMixes(state.contextualMixes, filteredMixes)) {
                    filteredMixes
                } else {
                    state.contextualMixes
                }
                val openDetail = state.selectedMixDetail
                if (applyMixes && filteredMixes != null && openDetail != null && !openDetail.isLoading) {
                    val updatedOpenMix = nextMixes.firstOrNull { it.slug == openDetail.mix.slug }
                    if (updatedOpenMix != null && openDetail.tracks.isEmpty() && updatedOpenMix.trackCount > 0) {
                        mixDetailToReload = updatedOpenMix
                    }
                }
                val nextProfile = if (applyProfile && fetchedProfile != null && state.cultureProfile != fetchedProfile) {
                    fetchedProfile
                } else {
                    state.cultureProfile
                }
                state.copy(
                    contextualMixes = nextMixes,
                    lastDiscoveryUpdatedMs = if (applyMixes && filteredMixes != null) {
                        System.currentTimeMillis()
                    } else {
                        state.lastDiscoveryUpdatedMs
                    },
                    selectedMixDetail = syncSelectedMixDetail(state.selectedMixDetail, nextMixes),
                    hasLoadedDiscoveryMeta = if (applyMixes) true else state.hasLoadedDiscoveryMeta,
                    cultureProfile = nextProfile,
                    hasLoadedCultureProfile = if (applyProfile) true else state.hasLoadedCultureProfile,
                )
            }
            mixDetailToReload?.let { openMixDetail(it) }
            if (mixesStillValid && filteredMixes != null) {
                syncDiscoveryProgressPolling()
            }

            if (filteredMixes != null || fetchedProfile != null) {
                withContext(Dispatchers.IO) {
                    if (sessionGen.get() != mySessionGen || !_uiState.value.config.isConfigured) {
                        return@withContext
                    }
                    if (filteredMixes != null && contextualMixesGen.get() == mixesGen) {
                        runCatching {
                            discoveryCache.saveMixes(
                                serverUrl = cfg.serverUrl,
                                username = cfg.username,
                                mixes = filteredMixes,
                                validUntilUnixMs = validUntilMs,
                                localHour = hour,
                                localWeekday = weekday,
                                dateKey = dateKey,
                            )
                        }
                    }
                    if (fetchedProfile != null && cultureProfileGen.get() == profileGen) {
                        runCatching { discoveryCache.saveCultureProfile(cfg.serverUrl, cfg.username, fetchedProfile) }
                    }
                }
            }

            // If live weather location is enabled and cached coords were absent or stale,
            // quietly fetch a fresh coarse fix in the background without blocking initial mixes.
            if (locationPermissionOk &&
                (cachedLoc == null || !cachedLoc.isFresh) &&
                contextualMixesGen.get() == mixesGen &&
                sessionGen.get() == mySessionGen
            ) {
                freshLocationMixesJob = viewModelScope.launch {
                    val freshCoords = withContext(Dispatchers.IO) {
                        runCatching {
                            CoarseLocationProvider.requestFreshCoarseCoordinates(appContext)
                        }.getOrNull()
                    } ?: return@launch
                    if (contextualMixesGen.get() != mixesGen || sessionGen.get() != mySessionGen) {
                        return@launch
                    }

                    val latestCfg = _uiState.value.config
                    if (!latestCfg.isConfigured || latestCfg.offlineOnly) {
                        return@launch
                    }
                    if (!latestCfg.liveWeatherLocationEnabled ||
                        !CoarseLocationProvider.hasCoarseLocationPermission(appContext)
                    ) {
                        SoulbeetCoreProvider.getOrNull()?.let { core ->
                            runCatching { core.setWeatherCoordinates(null, null) }
                        }
                        return@launch
                    }

                    SoulbeetCoreProvider.getOrNull()?.let { core ->
                        runCatching { core.setWeatherCoordinates(freshCoords.first, freshCoords.second) }
                    }

                    val differsMeaningfully = cachedLoc == null ||
                        abs(freshCoords.first - cachedLoc.lat) > COARSE_LOCATION_DELTA_THRESHOLD ||
                        abs(freshCoords.second - cachedLoc.lon) > COARSE_LOCATION_DELTA_THRESHOLD
                    if (!differsMeaningfully) return@launch

                    forceSyncCoreContextualMixesForAuto(explicitCoords = freshCoords)

                    val freshHour = LocalTime.now().hour
                    val freshWeekday = SoulbeetApiClient.currentIsoWeekday()
                    val freshDateKey = java.time.LocalDate.now().toString()
                    val freshMixes = apiClient.fetchContextualMixes(
                        config = latestCfg,
                        localHour = freshHour,
                        localWeekday = freshWeekday,
                        lat = freshCoords.first,
                        lon = freshCoords.second,
                    ).getOrNull()?.filterNot { it.kind == "seasonal" && it.trackCount == 0 && !it.isPreparing }
                        ?: return@launch

                    if (contextualMixesGen.get() != mixesGen ||
                        sessionGen.get() != mySessionGen ||
                        !_uiState.value.config.isConfigured
                    ) {
                        return@launch
                    }
                    val freshValidUntil = freshMixes.mapNotNull { it.validUntilUnixMs }.minOrNull()
                    mixesValidUntilUnixMs = freshValidUntil
                    mixesLastLocalHour = freshHour
                    mixesLastLocalWeekday = freshWeekday
                    mixesLastDateKey = freshDateKey
                    scheduleMixesBoundaryTimer(freshValidUntil)
                    _uiState.update { state ->
                        if (contextualMixesGen.get() != mixesGen ||
                            sessionGen.get() != mySessionGen ||
                            !state.config.isConfigured
                        ) {
                            return@update state
                        }
                        val nextMixes = if (!sameDisplayMixes(state.contextualMixes, freshMixes)) {
                            freshMixes
                        } else {
                            state.contextualMixes
                        }
                        state.copy(
                            contextualMixes = nextMixes,
                            lastDiscoveryUpdatedMs = System.currentTimeMillis(),
                            selectedMixDetail = syncSelectedMixDetail(state.selectedMixDetail, nextMixes),
                            hasLoadedDiscoveryMeta = true,
                        )
                    }
                    syncDiscoveryProgressPolling()
                    withContext(Dispatchers.IO) {
                        if (contextualMixesGen.get() == mixesGen &&
                            sessionGen.get() == mySessionGen &&
                            _uiState.value.config.isConfigured
                        ) {
                            runCatching {
                                discoveryCache.saveMixes(
                                    serverUrl = latestCfg.serverUrl,
                                    username = latestCfg.username,
                                    mixes = freshMixes,
                                    validUntilUnixMs = freshValidUntil,
                                    localHour = freshHour,
                                    localWeekday = freshWeekday,
                                    dateKey = freshDateKey,
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    private fun loadActiveTrackDetails(
        pb: MediaPlaybackUiState,
        trackChanged: Boolean,
        queueChanged: Boolean,
    ) {
        activeTrackDetailsJob?.cancel()
        val gen = activeTrackDetailsGen.incrementAndGet()
        val trackId = pb.currentTrackId
        val queueIds = pb.queueTrackIds

        if (trackChanged) {
            lyricsFetchSeq++
            lyricsJob?.cancel()
            lyricsJob = null
        }

        if (trackId.isNullOrBlank()) {
            _uiState.update { state ->
                state.copy(
                    playback = pb,
                    currentTrackDetails = null,
                    currentDiscoveryInfo = null,
                    queueTracks = emptyList(),
                    isLoadingQueue = false,
                    lyricsData = if (trackChanged) null else state.lyricsData,
                    lyricsError = if (trackChanged) null else state.lyricsError,
                    isFetchingLyrics = if (trackChanged) false else state.isFetchingLyrics,
                    lyricsFetched = if (trackChanged) false else state.lyricsFetched,
                )
            }
            return
        }

        var shouldFetchLyrics = false
        _uiState.update { state ->
            val willFetchLyrics = trackChanged && state.showLyricsPanel
            shouldFetchLyrics = willFetchLyrics
            val canFetchLyricsOnline = state.config.isConfigured && !state.config.offlineOnly
            val loadingQueue = queueIds.isNotEmpty() && (queueChanged || state.queueTracks.isEmpty())
            state.copy(
                playback = pb,
                currentTrackDetails = if (trackChanged) null else state.currentTrackDetails,
                currentDiscoveryInfo = if (trackChanged) null else state.currentDiscoveryInfo,
                queueTracks = if (queueIds.isEmpty()) emptyList() else state.queueTracks,
                isLoadingQueue = loadingQueue,
                lyricsData = if (trackChanged) null else state.lyricsData,
                lyricsError = when {
                    willFetchLyrics && !canFetchLyricsOnline -> "Go online to fetch synced lyrics"
                    trackChanged -> null
                    else -> state.lyricsError
                },
                isFetchingLyrics = when {
                    willFetchLyrics && canFetchLyricsOnline -> true
                    trackChanged -> false
                    else -> state.isFetchingLyrics
                },
                lyricsFetched = if (trackChanged) false else state.lyricsFetched,
            )
        }

        if (shouldFetchLyrics) {
            fetchCurrentTrackLyrics()
        }

        activeTrackDetailsJob = viewModelScope.launch(Dispatchers.IO) {
            val core = SoulbeetCoreProvider.getOrNull()
            if (core == null) {
                if (activeTrackDetailsGen.get() == gen) {
                    _uiState.update { it.copy(isLoadingQueue = false) }
                }
                return@launch
            }
            val details = runCatching { core.getTrack(trackId) }.getOrNull()
            val discovery = runCatching { core.listDiscoveryTriage(pendingOnly = true) }
                .getOrDefault(emptyList())
                .firstOrNull { it.songId == trackId }
            val queue = if (queueIds.isNotEmpty()) {
                val byId = runCatching { core.getTracksByIds(queueIds) }
                    .getOrDefault(emptyList())
                    .associateBy { it.id }
                val bridgeItems = mediaBridge.queueItems.value
                val bridgeById = bridgeItems.associateBy { it.songId }
                queueIds.mapIndexed { idx, id ->
                    byId[id]
                        ?: bridgeItems.getOrNull(idx)?.takeIf { it.songId == id }?.let { item ->
                            buildFallbackFfiTrack(
                                songId = item.songId,
                                title = item.title,
                                artist = item.artist,
                                album = item.album,
                                coverArtId = item.coverArtId,
                                durationMs = item.durationMs,
                            )
                        }
                        ?: bridgeById[id]?.let { item ->
                            buildFallbackFfiTrack(
                                songId = item.songId,
                                title = item.title,
                                artist = item.artist,
                                album = item.album,
                                coverArtId = item.coverArtId,
                                durationMs = item.durationMs,
                            )
                        }
                        ?: buildFallbackFfiTrack(
                            songId = id,
                            title = "Track",
                            artist = "",
                            album = "",
                            coverArtId = id,
                            durationMs = 0uL,
                        )
                }
            } else {
                emptyList()
            }
            if (activeTrackDetailsGen.get() != gen) return@launch
            _uiState.update { state ->
                if (activeTrackDetailsGen.get() != gen) return@update state
                state.copy(
                    currentTrackDetails = details,
                    currentDiscoveryInfo = discovery,
                    queueTracks = queue,
                    isLoadingQueue = false,
                )
            }
        }
    }

    fun dismissNotice() {
        bannerClearJob?.cancel()
        bannerClearJob = null
        _uiState.update { it.copy(notice = null) }
    }

    private fun showNotice(message: String, isError: Boolean = false) {
        bannerClearJob?.cancel()
        val next = UiNotice(message = message, isError = isError)
        _uiState.update { it.copy(notice = next) }
        val durationMs = if (isError) ERROR_NOTICE_DURATION_MS else INFO_NOTICE_DURATION_MS
        bannerClearJob = viewModelScope.launch {
            delay(durationMs)
            _uiState.update { if (it.notice == next) it.copy(notice = null) else it }
        }
    }

    private data class DiscoveryConfigKey(
        val serverUrl: String,
        val username: String,
        val offlineOnly: Boolean,
        val liveWeatherLocationEnabled: Boolean,
    ) {
        companion object {
            fun from(cfg: PersistedAppConfig): DiscoveryConfigKey = DiscoveryConfigKey(
                serverUrl = cfg.normalizedServerUrl(),
                username = cfg.username.trim(),
                offlineOnly = cfg.offlineOnly,
                liveWeatherLocationEnabled = cfg.liveWeatherLocationEnabled,
            )
        }
    }

    private fun stopDiscoveryProgressPolling() {
        discoveryProgressPollJob?.cancel()
        discoveryProgressPollJob = null
    }

    private fun syncDiscoveryProgressPolling() {
        val snapshot = _uiState.value
        val cfg = snapshot.config
        if (!cfg.isConfigured || cfg.offlineOnly || snapshot.contextualMixes.none { it.isPreparing }) {
            stopDiscoveryProgressPolling()
            return
        }
        if (discoveryProgressPollJob?.isActive == true) return
        val mySessionGen = sessionGen.get()
        discoveryProgressPollJob = viewModelScope.launch {
            var wasRunning = false
            var idleOnlyPolls = 0
            var consecutiveErrors = 0
            try {
                while (isActive) {
                    delay(DISCOVERY_PROGRESS_POLL_INTERVAL_MS)
                    if (sessionGen.get() != mySessionGen) break
                    val currentState = _uiState.value
                    val latestCfg = currentState.config
                    if (!latestCfg.isConfigured || latestCfg.offlineOnly) break
                    val currentMixes = currentState.contextualMixes
                    if (currentMixes.none { it.isPreparing }) break

                    val progress = apiClient.fetchDiscoveryProgress(latestCfg).getOrNull()
                    if (progress == null) {
                        consecutiveErrors += 1
                        if (consecutiveErrors >= MAX_DISCOVERY_PROGRESS_POLL_ERRORS) {
                            break
                        }
                        continue
                    }
                    consecutiveErrors = 0
                    if (sessionGen.get() != mySessionGen) break

                    val isRunning = progress.status.equals("Running", ignoreCase = true)
                    val isTerminal = progress.status.equals("Complete", ignoreCase = true) ||
                        progress.status.equals("Error", ignoreCase = true)
                    val terminalKey = if (isTerminal) {
                        "${progress.status}:${progress.startedAt.orEmpty()}:${progress.completedAt.orEmpty()}"
                    } else {
                        null
                    }
                    val isUnhandledTerminal = isTerminal && terminalKey != lastHandledTerminalProgressKey

                    val prevPreparingSlugs = currentMixes
                        .filter { it.isPreparing }
                        .mapTo(HashSet()) { it.slug }
                    val overlaid = overlayDiscoveryProgress(currentMixes, progress)
                    val nextPreparingSlugs = overlaid
                        .filter { it.isPreparing }
                        .mapTo(HashSet()) { it.slug }
                    val anyFinished = prevPreparingSlugs.any { it !in nextPreparingSlugs }

                    if (!sameDisplayMixes(currentMixes, overlaid)) {
                        _uiState.update { state ->
                            if (sessionGen.get() != mySessionGen || !state.config.isConfigured) {
                                return@update state
                            }
                            val latestOverlaid = overlayDiscoveryProgress(state.contextualMixes, progress)
                            val nextDetail = syncSelectedMixDetail(state.selectedMixDetail, latestOverlaid)
                            if (sameDisplayMixes(state.contextualMixes, latestOverlaid) &&
                                nextDetail === state.selectedMixDetail
                            ) {
                                state
                            } else {
                                state.copy(
                                    contextualMixes = latestOverlaid,
                                    selectedMixDetail = nextDetail,
                                )
                            }
                        }
                    }

                    val hadActiveRunMix = currentMixes.any {
                        it.preparationState.equals("preparing", ignoreCase = true) ||
                            it.preparationPhase.equals("Waiting", ignoreCase = true)
                    }

                    if (isRunning) {
                        wasRunning = true
                        idleOnlyPolls = 0
                        lastHandledTerminalProgressKey = null
                    }

                    if (anyFinished || (wasRunning && !isRunning) || (!isRunning && hadActiveRunMix) || isUnhandledTerminal) {
                        wasRunning = false
                        if (terminalKey != null) {
                            lastHandledTerminalProgressKey = terminalKey
                        }
                        scheduleMixesDomainRefresh(alsoSyncCore = true)
                        if (isTerminal || !isRunning || nextPreparingSlugs.isEmpty()) {
                            break
                        }
                    } else if (isTerminal) {
                        // Already-handled terminal snapshot during server TTL: treat like Idle
                        // and exit cleanly without re-triggering a refresh storm.
                        break
                    } else if (!isRunning) {
                        idleOnlyPolls += 1
                        if (idleOnlyPolls >= 2) {
                            // Only idle-pending mixes remain and no server generation is running;
                            // wait for a WebSocket mixes/discovery domain change to resume polling.
                            break
                        }
                    }
                }
            } finally {
                if (discoveryProgressPollJob === coroutineContext[Job]) {
                    discoveryProgressPollJob = null
                }
            }
        }
    }

    companion object {
        private const val IMMEDIATE_PIN_DOWNLOAD_CAP = 25
        private const val INFO_NOTICE_DURATION_MS = 3_000L
        private const val ERROR_NOTICE_DURATION_MS = 4_500L
        private const val WORK_IMMEDIATE_AUTO_CACHE = "soulbeet_immediate_auto_cache"
        private const val LOCAL_SEARCH_DEBOUNCE_MS = 60L
        private const val REMOTE_SEARCH_DEBOUNCE_MS = 250L
        private const val COARSE_LOCATION_DELTA_THRESHOLD = 0.05
        private const val DISCOVERY_PROGRESS_POLL_INTERVAL_MS = 4_000L
        private const val MAX_DISCOVERY_PROGRESS_POLL_ERRORS = 3
    }
}

internal fun FfiDiscoveryTrack.isSeasonalDiscoveryTrack(): Boolean {
    return !mixSlug.isNullOrBlank() ||
        profileSlug?.startsWith("Seasonal:", ignoreCase = true) == true
}

internal fun buildDiscoveryTriageDeck(
    discovery: List<FfiDiscoveryTrack>,
    hidden: Set<String>,
    triageTrackMap: Map<String, FfiTrack>,
    offlineIds: Set<String>,
): List<TriageCardItem> {
    return discovery
        .filterNot { d ->
            d.isSeasonalDiscoveryTrack() ||
                (d.id.isNotBlank() && hidden.contains(d.id)) ||
                (!d.songId.isNullOrBlank() && hidden.contains(d.songId))
        }
        .map { d ->
            val tr = d.songId?.let { triageTrackMap[it] }?.let { local ->
                if (!local.isDiscovery && d.status.equals("pending", ignoreCase = true)) {
                    local.copy(isDiscovery = true)
                } else {
                    local
                }
            }
            TriageCardItem(
                discovery = d,
                track = tr,
                isOfflineCached = d.songId?.let { offlineIds.contains(it) } ?: false,
            )
        }
}

internal fun syncSelectedMixDetail(
    detail: MixDetailUi?,
    mixes: List<ContextualMixUi>,
): MixDetailUi? {
    val current = detail ?: return null
    val live = mixes.firstOrNull { it.slug == current.mix.slug } ?: return current
    return if (!current.mix.sameDisplayContent(live)) {
        current.copy(mix = live)
    } else {
        current
    }
}

internal fun sanitizeCachedMixesForBoot(
    mixes: List<ContextualMixUi>,
    offlineOnly: Boolean,
): List<ContextualMixUi> = mixes.map { mix ->
    if (offlineOnly) {
        mix.copy(
            preparationState = null,
            preparationPhase = null,
            preparationCurrent = null,
            preparationTotal = null,
        )
    } else {
        val downgradedState = when {
            mix.preparationState == null -> null
            mix.trackCount == 0 && mix.kind.equals("rolling", ignoreCase = true) -> "pending"
            else -> null
        }
        mix.copy(
            preparationState = downgradedState,
            preparationPhase = null,
            preparationCurrent = null,
            preparationTotal = null,
        )
    }
}.filterNot {
    it.kind == "seasonal" && it.trackCount == 0 && !it.isPreparing
}

internal fun overlayDiscoveryProgress(
    mixes: List<ContextualMixUi>,
    progress: DiscoveryProgressUi?,
): List<ContextualMixUi> {
    if (mixes.isEmpty() || progress == null) return mixes
    val isTerminal = progress.status.equals("Complete", ignoreCase = true) ||
        progress.status.equals("Error", ignoreCase = true)
    if (isTerminal) {
        return mixes.map { mix ->
            if (mix.trackCount == 0 && mix.kind.equals("rolling", ignoreCase = true)) {
                mix.copy(
                    preparationState = "pending",
                    preparationPhase = null,
                    preparationCurrent = null,
                    preparationTotal = null,
                )
            } else {
                mix.copy(
                    preparationState = null,
                    preparationPhase = null,
                    preparationCurrent = null,
                    preparationTotal = null,
                )
            }
        }
    }
    if (!progress.status.equals("Running", ignoreCase = true)) return mixes
    return mixes.map { mix ->
        val matched = progress.profiles.firstOrNull { p ->
            matchesMixProgress(mix, p.profile)
        } ?: return@map mix

        val phase = matched.phase
        when {
            phase.equals("Done", ignoreCase = true) || phase.equals("Skipped", ignoreCase = true) -> {
                mix.copy(
                    preparationState = null,
                    preparationPhase = null,
                    preparationCurrent = null,
                    preparationTotal = null,
                )
            }
            phase.equals("Waiting", ignoreCase = true) -> {
                mix.copy(
                    preparationState = "pending",
                    preparationPhase = "Waiting",
                    preparationCurrent = null,
                    preparationTotal = null,
                )
            }
            else -> {
                mix.copy(
                    preparationState = "preparing",
                    preparationPhase = phase,
                    preparationCurrent = matched.current,
                    preparationTotal = matched.total,
                )
            }
        }
    }
}

private fun matchesMixProgress(mix: ContextualMixUi, profileName: String): Boolean {
    val trimmed = profileName.trim()
    if (trimmed.isEmpty()) return false
    return when (mix.kind.lowercase(java.util.Locale.ROOT)) {
        "rolling" -> mix.slug.equals(trimmed, ignoreCase = true)
        "seasonal" -> trimmed.equals("Seasonal: ${mix.title}", ignoreCase = true) ||
            trimmed.equals("Seasonal:${mix.slug}", ignoreCase = true) ||
            trimmed.equals("Seasonal: ${mix.slug}", ignoreCase = true)
        else -> false
    }
}

/**
 * Stable per-row key for tracking in-flight Acquire & Play progress on catalog search results.
 * Prefers a non-empty MusicBrainz recording MBID, then a non-empty provider track ID (so Deezer
 * tracks without MBIDs remain collision-free), and finally falls back to Unicode `Locale.ROOT`
 * `artist::title::album`.
 */
internal fun acquireTrackKey(
    mbid: String?,
    artist: String,
    title: String,
    album: String? = null,
    trackId: String? = null,
): String {
    val trimmedMbid = mbid?.trim().orEmpty()
    if (trimmedMbid.isNotEmpty()) {
        return "mbid:${trimmedMbid.lowercase(java.util.Locale.ROOT)}"
    }
    val trimmedTrackId = trackId?.trim().orEmpty()
    if (trimmedTrackId.isNotEmpty()) {
        return "id:${trimmedTrackId.lowercase(java.util.Locale.ROOT)}"
    }
    val normArtist = artist.trim().lowercase(java.util.Locale.ROOT)
    val normTitle = title.trim().lowercase(java.util.Locale.ROOT)
    val normAlbum = album?.trim().orEmpty().lowercase(java.util.Locale.ROOT)
    return "$normArtist::$normTitle::$normAlbum"
}

internal fun acquireTrackKey(match: FfiOnlineTrackMatch): String = acquireTrackKey(
    mbid = match.mbid,
    artist = match.artist,
    title = match.title,
    album = match.album,
    trackId = match.id,
)

internal fun mergeLocalSearchResults(
    current: FfiSearchResults?,
    local: FfiSearchResults,
    isOfflineOnly: Boolean,
): FfiSearchResults {
    val preserved = if (!isOfflineOnly &&
        current != null &&
        current.query.trim().equals(local.query.trim(), ignoreCase = true)
    ) {
        current
    } else {
        null
    }
    return if (preserved != null) {
        local.copy(
            offlineOnly = false,
            onlineTracks = preserved.onlineTracks,
            onlineAlbums = preserved.onlineAlbums,
            onlineArtists = preserved.onlineArtists,
            remoteProvider = preserved.remoteProvider,
            remoteFallbackUsed = preserved.remoteFallbackUsed,
        )
    } else {
        local.copy(offlineOnly = isOfflineOnly)
    }
}

internal fun mergeRemoteCatalogResults(
    current: FfiSearchResults?,
    query: String,
    remote: FfiRemoteCatalogResults,
): FfiSearchResults {
    val base = current?.takeIf { it.query.trim().equals(query.trim(), ignoreCase = true) }
        ?: FfiSearchResults(
            query = query,
            offlineOnly = false,
            elapsedMs = 0uL,
            localTracks = emptyList(),
            localAlbums = emptyList(),
            localArtists = emptyList(),
            onlineTracks = emptyList(),
            onlineAlbums = emptyList(),
            onlineArtists = emptyList(),
            remoteProvider = null,
            remoteFallbackUsed = false,
        )
    return base.copy(
        offlineOnly = false,
        onlineTracks = remote.tracks,
        onlineAlbums = remote.albums,
        onlineArtists = remote.artists,
        remoteProvider = remote.provider,
        remoteFallbackUsed = remote.fallbackUsed,
    )
}

internal fun formatFanCount(fanCount: ULong?): String? {
    val count = fanCount ?: return null
    if (count == 0uL) return null
    return when {
        count >= 1_000_000uL -> {
            val millions = count.toDouble() / 1_000_000.0
            val formatted = String.format(java.util.Locale.ROOT, "%.1f", millions).removeSuffix(".0")
            "${formatted}M fans"
        }
        count >= 1_000uL -> {
            val thousands = count.toDouble() / 1_000.0
            val formatted = String.format(java.util.Locale.ROOT, "%.1f", thousands).removeSuffix(".0")
            "${formatted}K fans"
        }
        count == 1uL -> "1 fan"
        else -> "$count fans"
    }
}

internal fun formatReleaseYear(releaseDate: String?): String? {
    val trimmed = releaseDate?.trim().orEmpty()
    if (trimmed.length < 4) return null
    val prefix = trimmed.substring(0, 4)
    return if (prefix.all { it.isDigit() }) prefix else null
}

internal fun formatRemoteAlbumMeta(album: FfiOnlineAlbumMatch): String {
    val parts = mutableListOf<String>()
    formatReleaseYear(album.releaseDate)?.let { parts.add(it) }
    val types = album.releaseTypes.map { it.trim() }.filter { it.isNotEmpty() }
    if (types.isNotEmpty()) {
        parts.add(types.joinToString(" / "))
    }
    val trackCount = album.trackCount
    if (trackCount != null && trackCount > 0u) {
        parts.add(if (trackCount == 1u) "1 track" else "$trackCount tracks")
    }
    return parts.joinToString(" · ")
}

internal fun formatDownloadAlbumQueuedMessage(albumTitle: String): String {
    val trimmed = albumTitle.trim()
    return if (trimmed.isNotEmpty()) {
        "Queued \"$trimmed\" for download"
    } else {
        "Queued album for download"
    }
}

internal fun defaultAscendingForTrackSort(sort: FfiTrackSort): Boolean = when (sort) {
    FfiTrackSort.TITLE,
    FfiTrackSort.ARTIST,
    FfiTrackSort.ALBUM,
    -> true
    FfiTrackSort.RECENTLY_ADDED,
    FfiTrackSort.PLAY_COUNT,
    FfiTrackSort.RATING,
    FfiTrackSort.YEAR,
    FfiTrackSort.DURATION,
    -> false
}

internal fun trackSortLabel(sort: FfiTrackSort): String = when (sort) {
    FfiTrackSort.TITLE -> "Title"
    FfiTrackSort.ARTIST -> "Artist"
    FfiTrackSort.ALBUM -> "Album"
    FfiTrackSort.RECENTLY_ADDED -> "Recently Added"
    FfiTrackSort.PLAY_COUNT -> "Most Played"
    FfiTrackSort.RATING -> "Rating"
    FfiTrackSort.YEAR -> "Year"
    FfiTrackSort.DURATION -> "Duration"
}

/**
 * Pure state-transition rule for Soulbeet Connect 2.0 Remote Control Mode:
 * - Clears back to local (`null`) when disconnected, when the controlled device leaves the device
 *   list, or when the controlled device resolves to self.
 * - Auto-enters Remote Control Mode for another active device when local ExoPlayer is not playing
 *   and the user has not explicitly dismissed auto-control for that active device.
 */
internal fun resolveRemoteControlTarget(
    connectState: FfiConnectState?,
    selfDeviceId: String,
    currentControlledId: String?,
    localIsPlaying: Boolean,
    dismissedDeviceId: String?,
): String? {
    if (connectState == null || !connectState.connected) return null
    val deviceIds = connectState.devices.mapTo(HashSet()) { it.deviceId }

    if (currentControlledId != null) {
        if (currentControlledId == selfDeviceId || currentControlledId !in deviceIds) {
            return null
        }
        return currentControlledId
    }

    if (localIsPlaying || selfDeviceId.isBlank()) return null
    val activeId = connectState.activeDeviceId ?: return null
    if (activeId == selfDeviceId) return null
    if (activeId !in deviceIds) return null
    if (activeId == dismissedDeviceId) return null
    val activeDev = connectState.devices.firstOrNull { it.deviceId == activeId } ?: return null
    val activeSnap = connectState.snapshots[activeId] ?: activeDev.snapshot
    val hasActiveSession = activeSnap?.let { it.isPlaying || !it.songId.isNullOrBlank() } == true
    if (!hasActiveSession) return null
    return activeId
}

internal fun FfiPlaybackSnapshot.hasTransferableContent(): Boolean =
    !songId.isNullOrBlank() || queueSongIds.isNotEmpty() || queueTracks.isNotEmpty()

internal data class ResolvedTransferSource(
    val snapshot: FfiPlaybackSnapshot,
    val fromLocalPlayback: Boolean,
)

/**
 * Resolves the authoritative snapshot to transfer to another Connect device.
 * When in Remote Control Mode with an active remote snapshot, interpolates the controlled device's
 * full snapshot (matching Web's `build_transfer_snapshot` and Desktop's `resolve_transfer_snapshot`)
 * instead of reading stale paused local ExoPlayer state.
 */
internal fun resolveTransferPlaybackSource(
    isRemoteControlling: Boolean,
    controlledSnapshot: FfiPlaybackSnapshot?,
    receivedAtWallMs: Long?,
    optimisticRemoteSeek: Pair<Long, Long>?,
    nowMs: Long = System.currentTimeMillis(),
    buildLocalSnapshot: () -> FfiPlaybackSnapshot,
): ResolvedTransferSource {
    if (isRemoteControlling && controlledSnapshot != null && controlledSnapshot.hasTransferableContent()) {
        val interpolatedPosMs = if (optimisticRemoteSeek != null && nowMs - optimisticRemoteSeek.second < 1_500L) {
            if (controlledSnapshot.isPlaying) {
                val elapsed = (nowMs - optimisticRemoteSeek.second).coerceAtLeast(0L)
                val dur = controlledSnapshot.durationMs.toLong().coerceAtLeast(0L)
                val pos = optimisticRemoteSeek.first + elapsed
                if (dur > 0L) pos.coerceAtMost(dur) else pos
            } else {
                optimisticRemoteSeek.first
            }
        } else {
            interpolateSnapshotPositionMs(
                snapshot = controlledSnapshot,
                nowMs = nowMs,
                receivedAtWallMs = receivedAtWallMs,
            )
        }.coerceAtLeast(0L)
        return ResolvedTransferSource(
            snapshot = controlledSnapshot.copy(
                positionMs = interpolatedPosMs.toULong(),
                updatedAtMs = nowMs,
                updatedAtUnix = nowMs / 1_000L,
            ),
            fromLocalPlayback = false,
        )
    }
    return ResolvedTransferSource(
        snapshot = buildLocalSnapshot(),
        fromLocalPlayback = true,
    )
}

/**
 * Executes a Connect playback transfer and pauses local ExoPlayer ONLY after the transfer succeeds
 * AND only when transferring from local phone playback.
 */
internal suspend fun executeConnectTransfer(
    core: CoreClient,
    targetDeviceId: String,
    source: ResolvedTransferSource,
    pauseLocalPlayback: suspend () -> Unit,
    onConnectStateRefreshed: (FfiConnectState) -> Unit,
): Result<Unit> {
    val result = runCatching {
        core.connectTransferPlaybackTo(targetDeviceId, source.snapshot)
    }
    if (result.isSuccess) {
        if (source.fromLocalPlayback) {
            pauseLocalPlayback()
        }
        runCatching { core.connectState() }.getOrNull()?.let(onConnectStateRefreshed)
    }
    return result
}

internal data class RemoteHydrationKey(
    val controlledDeviceId: String,
    val songId: String?,
    val queueSongIds: List<String>,
    val queueTrackIds: List<String>,
    val queueTracksOffset: UInt,
    val queueWindowStart: UInt,
    val isPendingDiscovery: Boolean,
)

internal fun buildRemoteHydrationKey(
    controlledDeviceId: String?,
    snapshot: FfiPlaybackSnapshot?,
): RemoteHydrationKey? {
    if (controlledDeviceId == null || snapshot == null) return null
    return RemoteHydrationKey(
        controlledDeviceId = controlledDeviceId,
        songId = snapshot.songId,
        queueSongIds = snapshot.queueSongIds,
        queueTrackIds = snapshot.queueTracks.map { it.songId },
        queueTracksOffset = snapshot.queueTracksOffset,
        queueWindowStart = snapshot.queueWindowStart,
        isPendingDiscovery = snapshot.isPendingDiscovery,
    )
}

/**
 * Memoizes remote snapshot hydration by structural queue/track identity so 5-second position ticks
 * and 25-second keepalives never wipe hydrated `remoteQueueTracks` with un-hydrated stubs or re-hit
 * local SQLite unnecessarily.
 */
internal class RemoteSnapshotHydrator(
    private val scope: CoroutineScope,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val coreProvider: () -> CoreClient?,
    private val isStillControlled: (String) -> Boolean,
    private val onApplyImmediateQueue: (List<FfiTrack>) -> Unit,
    private val onClearDetails: () -> Unit,
    private val onApplyHydrated: (FfiTrack?, FfiDiscoveryTrack?, List<FfiTrack>) -> Unit,
) {
    private var job: Job? = null
    private val generation = java.util.concurrent.atomic.AtomicLong(0L)
    private var lastKey: RemoteHydrationKey? = null

    fun clear(clearUiState: Boolean = false) {
        lastKey = null
        job?.cancel()
        job = null
        generation.incrementAndGet()
        if (clearUiState) {
            onClearDetails()
        }
    }

    fun onSnapshotUpdate(
        controlledDeviceId: String?,
        snapshot: FfiPlaybackSnapshot?,
        force: Boolean = false,
    ): Boolean {
        if (controlledDeviceId == null) {
            clear(clearUiState = false)
            return false
        }
        if (snapshot == null) {
            val hadKey = lastKey != null
            clear(clearUiState = hadKey || force)
            return hadKey || force
        }
        val nextKey = buildRemoteHydrationKey(controlledDeviceId, snapshot)
        if (!force && nextKey == lastKey) {
            return false
        }
        lastKey = nextKey
        job?.cancel()
        val gen = generation.incrementAndGet()

        val songId = snapshot.songId
        val activeRow = activeRemoteQueueRow(snapshot)
        val hasQueueTracks = snapshot.queueTracks.isNotEmpty()
        val displaySongIds = if (hasQueueTracks) {
            snapshot.queueTracks.map { it.songId }
        } else {
            snapshot.queueSongIds
        }
        val immediateQueue = if (hasQueueTracks) {
            snapshot.queueTracks.mapIndexed { rowIdx, item ->
                val isActiveRow = activeRow != null && rowIdx == activeRow
                val snapMatch = snapshot.takeIf { isActiveRow && it.songId == item.songId }
                buildFallbackFfiTrack(
                    songId = item.songId,
                    title = item.title.takeIf { it.isNotBlank() }
                        ?: snapMatch?.title?.takeIf { it.isNotBlank() }
                        ?: "Track",
                    artist = item.artist.takeIf { it.isNotBlank() } ?: snapMatch?.artist.orEmpty(),
                    album = item.album.takeIf { it.isNotBlank() } ?: snapMatch?.album.orEmpty(),
                    coverArtId = item.coverArtId?.takeIf { it.isNotBlank() }
                        ?: snapMatch?.coverArtId?.takeIf { it.isNotBlank() }
                        ?: item.songId,
                    durationMs = item.durationMs.takeIf { it > 0uL } ?: (snapMatch?.durationMs ?: 0uL),
                    isDiscovery = snapMatch?.isPendingDiscovery ?: false,
                )
            }
        } else {
            displaySongIds.mapIndexed { rowIdx, id ->
                val isActiveRow = activeRow != null && rowIdx == activeRow
                val snapMatch = snapshot.takeIf { isActiveRow && it.songId == id }
                buildFallbackFfiTrack(
                    songId = id,
                    title = snapMatch?.title?.takeIf { it.isNotBlank() } ?: "Track",
                    artist = snapMatch?.artist.orEmpty(),
                    album = snapMatch?.album.orEmpty(),
                    coverArtId = snapMatch?.coverArtId?.takeIf { it.isNotBlank() } ?: id,
                    durationMs = snapMatch?.durationMs ?: 0uL,
                    isDiscovery = snapMatch?.isPendingDiscovery ?: false,
                )
            }
        }
        onApplyImmediateQueue(immediateQueue)

        job = scope.launch {
            val core = coreProvider()
            if (core == null) {
                if (generation.get() == gen) {
                    lastKey = null
                }
                return@launch
            }
            val (trackDetail, discoveryInfo, enrichedQueue) = withContext(ioDispatcher) {
                val td = songId?.takeIf { it.isNotBlank() }?.let { id ->
                    runCatching { core.getTrack(id) }.getOrNull()
                }
                val disc = songId?.takeIf { it.isNotBlank() }?.let { id ->
                    runCatching { core.listDiscoveryTriage(pendingOnly = true) }
                        .getOrDefault(emptyList())
                        .firstOrNull { it.songId == id }
                }
                val hydratedQueue = if (displaySongIds.isNotEmpty()) {
                    hydrateConnectTracks(
                        core = core,
                        songIds = displaySongIds,
                        fallbackItems = snapshot.queueTracks,
                        fallbackActiveSnapshot = snapshot,
                        activeSongId = songId,
                        activeIndex = activeRow ?: -1,
                        activeIsPendingDiscovery = snapshot.isPendingDiscovery,
                    )
                } else {
                    emptyList()
                }
                Triple(td, disc, hydratedQueue)
            }
            if (generation.get() != gen || !isStillControlled(controlledDeviceId)) return@launch
            onApplyHydrated(trackDetail, discoveryInfo, enrichedQueue)
        }
        return true
    }
}

internal fun applyOptimisticStarToRemoteState(
    state: AppUiState,
    trackId: String,
    starred: Boolean,
): AppUiState {
    if (trackId.isBlank()) return state
    val updatedDetails = when {
        state.remoteTrackDetails?.id == trackId -> state.remoteTrackDetails.copy(
            starred = starred,
            isDiscovery = if (starred) false else state.remoteTrackDetails.isDiscovery,
        )
        state.remoteTrackDetails == null &&
            state.isRemoteControlling &&
            state.controlledSnapshot?.songId == trackId -> {
            val snap = state.controlledSnapshot!!
            buildFallbackFfiTrack(
                songId = trackId,
                title = snap.title.orEmpty(),
                artist = snap.artist.orEmpty(),
                album = snap.album.orEmpty(),
                coverArtId = snap.coverArtId,
                durationMs = snap.durationMs,
                isDiscovery = if (starred) false else snap.isPendingDiscovery,
            ).copy(starred = starred)
        }
        else -> state.remoteTrackDetails
    }
    val updatedDiscovery = if (starred && state.remoteDiscoveryInfo?.songId == trackId) {
        null
    } else {
        state.remoteDiscoveryInfo
    }
    val hasQueueMatch = state.remoteQueueTracks.any { it.id == trackId }
    val updatedQueue = if (hasQueueMatch) {
        state.remoteQueueTracks.map { track ->
            if (track.id == trackId) {
                track.copy(
                    starred = starred,
                    isDiscovery = if (starred) false else track.isDiscovery,
                )
            } else {
                track
            }
        }
    } else {
        state.remoteQueueTracks
    }
    if (updatedDetails === state.remoteTrackDetails &&
        updatedDiscovery === state.remoteDiscoveryInfo &&
        updatedQueue === state.remoteQueueTracks
    ) {
        return state
    }
    return state.copy(
        remoteTrackDetails = updatedDetails,
        remoteDiscoveryInfo = updatedDiscovery,
        remoteQueueTracks = updatedQueue,
    )
}

internal fun applyOptimisticRatingToRemoteState(
    state: AppUiState,
    trackId: String,
    rating: Int,
): AppUiState {
    if (trackId.isBlank()) return state
    val clamped = rating.coerceIn(0, 5).toLong()
    val updatedDetails = when {
        state.remoteTrackDetails?.id == trackId -> state.remoteTrackDetails.copy(
            userRating = clamped,
        )
        state.remoteTrackDetails == null &&
            state.isRemoteControlling &&
            state.controlledSnapshot?.songId == trackId -> {
            val snap = state.controlledSnapshot!!
            buildFallbackFfiTrack(
                songId = trackId,
                title = snap.title.orEmpty(),
                artist = snap.artist.orEmpty(),
                album = snap.album.orEmpty(),
                coverArtId = snap.coverArtId,
                durationMs = snap.durationMs,
                isDiscovery = snap.isPendingDiscovery,
            ).copy(userRating = clamped)
        }
        else -> state.remoteTrackDetails
    }
    val hasQueueMatch = state.remoteQueueTracks.any { it.id == trackId }
    val updatedQueue = if (hasQueueMatch) {
        state.remoteQueueTracks.map { track ->
            if (track.id == trackId) track.copy(userRating = clamped) else track
        }
    } else {
        state.remoteQueueTracks
    }
    if (updatedDetails === state.remoteTrackDetails && updatedQueue === state.remoteQueueTracks) {
        return state
    }
    return state.copy(
        remoteTrackDetails = updatedDetails,
        remoteQueueTracks = updatedQueue,
    )
}

/**
 * Resolves the true 0-based queue index of [trackId] inside a controlled remote device's
 * [FfiPlaybackSnapshot], accounting for both `queueTracksOffset` and `queueWindowStart` and
 * preferring the currently active queue occurrence when duplicates exist.
 */
internal fun findRemoteQueueIndexForTrackId(
    snapshot: FfiPlaybackSnapshot,
    trackId: String,
): UInt? {
    if (trackId.isBlank()) return null
    if (snapshot.queueTracks.isNotEmpty()) {
        val activeRow = activeRemoteQueueRow(snapshot)
        if (activeRow != null && snapshot.queueTracks.getOrNull(activeRow)?.songId == trackId) {
            return remoteQueueIndexForRow(snapshot, activeRow)
        }
        val rowIdx = snapshot.queueTracks.indexOfFirst { it.songId == trackId }
        if (rowIdx >= 0) {
            return remoteQueueIndexForRow(snapshot, rowIdx)
        }
    }
    if (snapshot.queueSongIds.isNotEmpty()) {
        val activeIdIdx = snapshot.queueIndex.toInt()
        if (activeIdIdx in snapshot.queueSongIds.indices && snapshot.queueSongIds[activeIdIdx] == trackId) {
            return (snapshot.queueWindowStart.toLong() + activeIdIdx.toLong())
                .coerceIn(0L, UInt.MAX_VALUE.toLong())
                .toUInt()
        }
        val idIdx = snapshot.queueSongIds.indexOfFirst { it == trackId }
        if (idIdx >= 0) {
            return (snapshot.queueWindowStart.toLong() + idIdx.toLong())
                .coerceIn(0L, UInt.MAX_VALUE.toLong())
                .toUInt()
        }
    }
    return null
}

/**
 * Resolves ALL 0-based queue indices of [trackId] inside a controlled remote device's
 * [FfiPlaybackSnapshot], sorted in descending order so consecutive `RemoveFromQueue` commands
 * never shift earlier target indices.
 */
internal fun findAllRemoteQueueIndicesForTrackId(
    snapshot: FfiPlaybackSnapshot,
    trackId: String,
): List<UInt> {
    if (trackId.isBlank()) return emptyList()
    val indices = LinkedHashSet<UInt>()
    if (snapshot.queueTracks.isNotEmpty()) {
        for (rowIdx in snapshot.queueTracks.indices) {
            if (snapshot.queueTracks[rowIdx].songId == trackId) {
                indices.add(remoteQueueIndexForRow(snapshot, rowIdx))
            }
        }
    }
    if (snapshot.queueSongIds.isNotEmpty()) {
        for (idIdx in snapshot.queueSongIds.indices) {
            if (snapshot.queueSongIds[idIdx] == trackId) {
                indices.add(
                    (snapshot.queueWindowStart.toLong() + idIdx.toLong())
                        .coerceIn(0L, UInt.MAX_VALUE.toLong())
                        .toUInt(),
                )
            }
        }
    }
    return indices.sortedDescending()
}
