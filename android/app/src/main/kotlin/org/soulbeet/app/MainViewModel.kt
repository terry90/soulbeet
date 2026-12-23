package org.soulbeet.app

import android.app.Application
import android.net.Uri
import android.os.Build
import android.view.accessibility.AccessibilityManager
import androidx.annotation.StringRes
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import androidx.work.WorkManager
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.job
import kotlinx.coroutines.launch
import kotlinx.coroutines.plus
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.data.AccountPairingServer
import org.soulbeet.app.data.AcquireAndPlayOutcome
import org.soulbeet.app.data.AlbumCurationResultUi
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.AlbumEditionUi
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.CachedShareNotificationPayload
import org.soulbeet.app.data.CoarseLocationProvider
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.ContextualMixTrackUi
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.DeviceAudioStorage
import org.soulbeet.app.data.DevicePairingController
import org.soulbeet.app.data.DevicePairingUiState
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.DiscoveryCacheStore
import org.soulbeet.app.data.DiscoveryProgressUi
import org.soulbeet.app.data.FailedSignIn
import org.soulbeet.app.data.FavoriteEraPortraitUi
import org.soulbeet.app.data.HourWindowUi
import org.soulbeet.app.data.ImportFailure
import org.soulbeet.app.data.IncomingRoute
import org.soulbeet.app.data.KeptImportUi
import org.soulbeet.app.data.LinkDeviceController
import org.soulbeet.app.data.LinkDeviceState
import org.soulbeet.app.data.LivingMixFilterTab
import org.soulbeet.app.data.NativeAuthExchangeResult
import org.soulbeet.app.data.NativeOidcController
import org.soulbeet.app.data.NativeOidcUiState
import org.soulbeet.app.data.OneStarController
import org.soulbeet.app.data.OneStarRatings
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.app.data.QueueCuts
import org.soulbeet.app.data.UndoHost
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.data.UndoOffer
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.RisingArtistPortraitUi
import org.soulbeet.app.data.SaveVibeMixRequestUi
import org.soulbeet.app.data.ServerAnswerException
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.data.ShareController
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.data.ShareNotificationStateStore
import org.soulbeet.app.data.ShareNotificationWorkScheduler
import org.soulbeet.app.data.SignInFailure
import org.soulbeet.app.data.SignInPlace
import org.soulbeet.app.data.SimilarLibraryTrackUi
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.TrackLyricsData
import org.soulbeet.app.data.TrackSoundSeedUi
import org.soulbeet.app.data.TransferCleanupController
import org.soulbeet.app.data.TransferImportController
import org.soulbeet.app.data.TransferRefusal
import org.soulbeet.app.data.UserCultureProfileUi
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibePresetUi
import org.soulbeet.app.data.VibeStudioController
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.WaitingRemovalStore
import org.soulbeet.app.data.WeatherConditionUi
import org.soulbeet.app.data.deletionLooks
import org.soulbeet.app.data.deletionWords
import org.soulbeet.app.data.failureReason
import org.soulbeet.app.data.formatShareError
import org.soulbeet.app.data.notRemovedNotice
import org.soulbeet.app.data.parseAudioQualityProfile
import org.soulbeet.app.data.parseNotificationEpochSec
import org.soulbeet.app.data.sameDisplayMixes
import org.soulbeet.app.data.serverIsAway
import org.soulbeet.app.data.toCachedSharePayload
import org.soulbeet.app.data.withTransfers
import org.soulbeet.app.data.words
import org.soulbeet.app.tv.TvHandoff
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.normalizeMixSlug
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.app.ui.screens.PlaylistImportActions
import org.soulbeet.app.ui.screens.line
import org.soulbeet.app.ui.screens.isCleartextNonPrivateUrl
import org.soulbeet.app.ui.screens.notice
import org.soulbeet.app.ui.screens.openWord
import org.soulbeet.core.FfiAcquireAndPlayEvent
import org.soulbeet.core.FfiAcquireAndPlayStage
import org.soulbeet.core.FfiAcquireChoiceCandidate
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiCachePolicy
import org.soulbeet.core.FfiClientBootstrap
import org.soulbeet.core.FfiNavidromeCredentials
import org.soulbeet.core.FfiAutoDownloadEvent
import org.soulbeet.core.FfiCacheStats
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDomainRevisions
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiOutboxSummary
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiRemoteAlbumDetail
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.core.FfiShareBatchDetail
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus
import org.soulbeet.core.FfiLibraryInsights
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.core.FfiShareHistoryEntry
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiShareTracksResponse
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.app.ui.LocaleManager
import org.soulbeet.media.FailureAction
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.DEFAULT_ENDLESS_BATCH_SIZE
import org.soulbeet.media.DEFAULT_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.MAX_ENDLESS_BATCH_SIZE
import org.soulbeet.media.MAX_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.MIN_ENDLESS_BATCH_SIZE
import org.soulbeet.media.MIN_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.app.data.MoodStart
import org.soulbeet.app.data.moodTrouble
import org.soulbeet.app.ui.titleRes
import org.soulbeet.media.ReplayGainCalculator
import org.soulbeet.media.ReplayGainMode
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.ManualPinDownloads
import org.soulbeet.media.PinDownloadPhase
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.R as MediaR
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.DiscoveryPlayWorker
import org.soulbeet.media.SoulbeetWorkScheduler
import org.soulbeet.media.endlessFeelToKey
import org.soulbeet.media.isPlayableOffline
import org.soulbeet.media.normalizeEndlessFeelKey
import org.soulbeet.media.parseEndlessFeel
import java.io.File
import java.time.LocalTime
import java.text.NumberFormat
import java.util.concurrent.ConcurrentHashMap
import kotlin.math.abs
import kotlin.math.roundToInt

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
    ALBUMS("Albums"),
    ARTISTS("Artists"),
    STARRED("Favorites"),
    DISCOVERY("Discovery"),
    STATS("Stats"),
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
    val songId: String = "",
    val index: Int = 0,
    val positionMs: Long = 0,
    val durationMs: Long = 0,
    val finishing: Boolean = false,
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
    val isConfirmation: Boolean = false,
    val action: NoticeAction? = null,
)

data class NoticeAction(val label: String, val run: () -> Unit)

typealias PinDownloadProgress = org.soulbeet.media.PinDownloadProgress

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

// Every mark a server has written, as `mix_mark` in lib/shared reads it: the whole comment or nothing.
private val MIX_MARK = Regex(
    "soulbeet:contextual:[a-z0-9_-]+( offline_priority)?|" +
        "(auto-managed by )?(soulbeet|soulful) discovery \\((conservative|balanced|adventurous)\\)",
    RegexOption.IGNORE_CASE,
)

/** What the listener wrote about a playlist, without the mark that ties one to its mix. */
internal fun listenerComment(comment: String?): String? =
    comment?.trim()?.takeUnless { it.isEmpty() || MIX_MARK.matches(it) }

/**
 * The mix a playlist belongs to: by the id the server gives, or the copy the app keeps of a mix
 * without a playlist. Never by the name, a listener can call their own playlist "Drive Mix".
 */
internal fun List<ContextualMixUi>.ofPlaylist(playlistId: String): ContextualMixUi? = firstOrNull {
    playlistId.isNotEmpty() && (it.navidromePlaylistId == playlistId || playlistId == "mix:${it.slug}")
}

data class ContainerDetailUi(
    val id: String,
    val kind: ContainerKind,
    val title: String,
    val subtitle: String,
    /** Of an album, without the year [subtitle] adds. */
    val artist: String = "",
    val year: Long? = null,
    val comment: String? = null,
    val coverArtId: String?,
    val pinTarget: FfiPinTarget?,
    val isPinned: Boolean,
    val tracks: List<FfiTrack>,
    /** How many [tracks] to expect while they load. */
    val songCount: Int = 0,
    val artistAlbums: List<FfiAlbum> = emptyList(),
    val artistTopTracks: List<FfiTrack> = emptyList(),
    val slug: String? = null,
    val playlistKind: String? = null,
    val isLoading: Boolean = false,
) {
    val isStaticUserPlaylist: Boolean get() = kind == ContainerKind.USER_PLAYLIST
    val isSmartOrSystemPlaylist: Boolean get() = kind == ContainerKind.SMART_PLAYLIST
}

internal fun computeArtistTopTracks(tracks: List<FfiTrack>, limit: Int = 5): List<FfiTrack> =
    tracks.sortedWith(
        compareByDescending<FfiTrack> { it.starred }
            .thenByDescending { it.userRating.toInt() }
            .thenByDescending { it.playCount }
            .thenBy { it.title.lowercase() },
    ).take(limit)

/** Songs on their way into a playlist. */
data class PlaylistAddition(val title: String, val artist: String, val songIds: List<String>)

/** An album the listener asked to delete. [preview] is null while the server checks who else listens to it. */
data class AlbumDeletionUi(
    val albumId: String,
    val albumName: String,
    val artist: String,
    val preview: AlbumDeleteGuardPreviewUi? = null,
    val busy: Boolean = false,
    /** The server gave no clear answer, and the app looks whether the album is gone. */
    val looking: Boolean = false,
)

/** A song the listener asked to remove. [preview] is null while the server checks who else listens to it. */
data class SongRemovalUi(
    val songId: String,
    val title: String,
    val artist: String,
    val preview: DeleteGuardPreviewUi? = null,
)

/** The editions of an album of the library. */
data class AlbumEditionsUi(
    val albumId: String,
    val title: String,
    val artist: String,
    /** Null while they load. */
    val editions: List<AlbumEditionUi>? = null,
    val failed: Boolean = false,
)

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

sealed interface TrackAcquireState {
    data class InFlight(
        val stageLabel: String,
        val requestId: String? = null,
        val jobId: String? = null,
        val batchId: String? = null,
        val trackedTransferKeys: Set<String> = emptySet(),
        val artist: String,
        val title: String,
        val album: String? = null,
        val recordingMbid: String? = null,
        val durationSecs: Long? = null,
        val startedAtMs: Long = System.currentTimeMillis(),
    ) : TrackAcquireState

    data class InLibrary(
        val songId: String,
    ) : TrackAcquireState

    data class NeedsManualChoice(
        val searchId: String,
        val candidates: List<FfiAcquireChoiceCandidate>,
        val bestScore: Double,
        val threshold: Double,
        val artist: String,
        val title: String,
        val album: String? = null,
        val recordingMbid: String? = null,
        val durationSecs: Long? = null,
    ) : TrackAcquireState

    /** Downloaded, and what is left to do with it is on the Transfers list. */
    data class NeedsAttention(val download: InFlight? = null) : TrackAcquireState

    /** Imported by a server that does not say whether the library shows it. */
    data object Imported : TrackAcquireState

    data class Failed(
        val message: String,
    ) : TrackAcquireState
}

sealed interface AlbumDownloadState {
    data class InFlight(
        val stageLabel: String,
        val batchId: String? = null,
        val trackedTransferKeys: Set<String> = emptySet(),
        val progress: Double? = null,
        val albumTitle: String,
        val artist: String,
        val albumId: String,
        val startedAtMs: Long = System.currentTimeMillis(),
    ) : AlbumDownloadState

    data class InLibrary(
        val albumId: String? = null,
    ) : AlbumDownloadState

    data class NeedsManualChoice(
        val batchId: String,
        val searchId: String,
        val candidates: List<FfiAcquireChoiceCandidate>,
        val reason: FfiManualReason,
        val albumTitle: String,
        val artist: String,
        val albumId: String,
    ) : AlbumDownloadState

    /** Downloaded, and what is left to do with it is on the Transfers list. */
    data class NeedsAttention(val download: InFlight? = null) : AlbumDownloadState

    /** Imported by a server that does not say whether the library shows it. */
    data class Imported(val download: InFlight) : AlbumDownloadState

    data class Failed(
        val message: String,
    ) : AlbumDownloadState
}

/** The rows of what was asked for in Search. */
internal fun FfiTransferSnapshot.itemsOf(download: TrackAcquireState.InFlight): List<FfiTransferItem> {
    val batchId = download.batchId?.takeIf { it.isNotBlank() }
    val jobId = download.jobId?.takeIf { it.isNotBlank() }
    val trackedKeys = download.trackedTransferKeys
    val normArtist = normalizeOwnershipToken(download.artist)
    val normTitle = normalizeOwnershipToken(download.title)
    return items.filter { item ->
        (batchId != null && item.batchId == batchId) ||
            (jobId != null && item.id == jobId) ||
            (trackedKeys.isNotEmpty() && (item.id in trackedKeys || item.item in trackedKeys)) ||
            (batchId == null && jobId == null && normArtist.isNotEmpty() && normTitle.isNotEmpty() &&
                normalizeOwnershipToken(item.artist) == normArtist &&
                normalizeOwnershipToken(item.title) == normTitle)
    }
}

internal fun FfiTransferSnapshot.groupOf(download: AlbumDownloadState.InFlight): FfiTransferGroup? {
    val batchId = download.batchId?.takeIf { it.isNotBlank() }
    val trackedKeys = download.trackedTransferKeys
    return groups.firstOrNull { g ->
        (batchId != null && g.batchId == batchId) ||
            (trackedKeys.isNotEmpty() && g.items.any { it.id in trackedKeys || it.item in trackedKeys })
    }
}

/** Whether its files are there, so that another download is not the way on. */
private fun FfiTransferSnapshot.waitsForListener(item: FfiTransferItem): Boolean =
    item.state == FfiTransferState.NEEDS_MATCH ||
        item.state == FfiTransferState.NEEDS_ATTENTION ||
        FfiTransferAction.TRY_AGAIN in item.menu ||
        groups.any { it.keptItem == item.item }

/** Whether the library shows it, as far as is known. */
private val FfiTransferItem.isInLibrary: Boolean
    get() = state == FfiTransferState.IN_LIBRARY || state == FfiTransferState.ALREADY_IN_LIBRARY

/** Whether nothing is left to do for it, as far as is known. */
private val FfiTransferItem.isImported: Boolean
    get() = isInLibrary || state == FfiTransferState.IMPORTED

private val FfiTransferItem.isOnItsWayIn: Boolean
    get() = state == FfiTransferState.WAITING ||
        state == FfiTransferState.ORGANIZING ||
        state == FfiTransferState.ADDING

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
    /** Offline Only is on: nothing is loaded, until it is loading again. */
    val offline: Boolean = false,
)

data class MatchPickerUiState(
    val itemKey: String,
    /** Its matches, once they are found. */
    val choices: FfiMatchChoices? = null,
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

/** Map the selected occurrence through the offline filter, including repeated songs. */
internal fun playableQueueIndex(
    tracks: List<FfiTrack>,
    startIndex: Int,
    offlineIds: Set<String>?,
): Int? {
    val selected = tracks.getOrNull(startIndex) ?: return null
    if (offlineIds == null) return startIndex
    if (selected.id !in offlineIds) return null
    return tracks.subList(0, startIndex).count { it.id in offlineIds }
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
                ?: contextualMixes.ofPlaylist(playbackOrigin.playlistId)?.let { normalizeMixSlug(it.slug) }
                ?: playlists.firstOrNull { it.id == playbackOrigin.playlistId }
                    ?.let { pl -> resolvePlaylistSleeveSlug(slug = pl.slug, kind = pl.kind) }
        }
        PlaybackOrigin.NonMix -> null
        PlaybackOrigin.UnknownExternal -> {
            val label = sourceLabel?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            // Only the title is known here, and a playlist of the listener can have the same one.
            if (playlists.any { it.kind == "user" && it.name.equals(label, ignoreCase = true) }) return null
            contextualMixes.firstOrNull { mix ->
                mix.title.equals(label, ignoreCase = true) ||
                    normalizeMixSlug(mix.slug) == normalizeMixSlug(label)
            }?.let { return normalizeMixSlug(it.slug) }

            playlists.firstOrNull { pl ->
                pl.name.equals(label, ignoreCase = true)
            }?.let { pl ->
                return resolvePlaylistSleeveSlug(slug = pl.slug, kind = pl.kind)
            }
            null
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
                    val plSlug = resolvePlaylistSleeveSlug(slug = pl.slug, kind = pl.kind)
                    isActiveMixSlug(playbackOrigin.slug, plSlug)
                }?.id
        }
        PlaybackOrigin.NonMix -> null
        PlaybackOrigin.UnknownExternal -> {
            val label = sourceLabel?.trim()?.takeIf { it.isNotEmpty() } ?: return null
            playlists.singleOrNull { it.name.equals(label, ignoreCase = true) }?.id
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

/** The songs to save, as they were when the dialog opened. */
data class SaveQueueUi(
    val songIds: List<String>,
    @StringRes val blocked: Int? = null,
    val saving: Boolean = false,
    @StringRes val error: Int? = null,
)

data class NotificationsInboxUiState(
    val isOpen: Boolean = false,
    val isLoading: Boolean = false,
    val items: List<FfiUserNotification> = emptyList(),
    val error: String? = null,
)

data class SharedBatchUiState(
    val isOpen: Boolean = false,
    val batchId: String = "",
    val recipientUserId: String? = null,
    val isLoading: Boolean = false,
    val detail: FfiShareBatchDetail? = null,
    val offlineFallback: CachedShareNotificationPayload? = null,
    val offlineCachedTrack: FfiTrack? = null,
    val error: String? = null,
    val isNotFound: Boolean = false,
    val isHydratingAction: Boolean = false,
    val indexingPollActive: Boolean = false,
)

data class ForegroundShareBannerUi(
    val notificationId: String,
    val batchId: String,
    val title: String,
    val body: String,
    val coalescedCount: Int = 1,
)

data class AppUiState(
    val isBooting: Boolean = true,
    val hasLoadedLibrarySnapshot: Boolean = false,
    val libraryOpenFailed: Boolean = false,
    val hasLoadedDiscoveryMeta: Boolean = false,
    val hasLoadedCultureProfile: Boolean = false,
    val isCompletingInitialSync: Boolean = false,
    val config: PersistedAppConfig = PersistedAppConfig(),
    val liveWeatherLocationEnabled: Boolean = false,
    /** The button whose sign-in is being set up. */
    val connecting: SignInPlace? = null,
    val failedSignIn: FailedSignIn? = null,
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
    val recentTracks: List<FfiTrack> = emptyList(),
    // Search
    val searchQuery: String = "",
    val searchFilter: SearchFilter = SearchFilter.ALL,
    val searchResults: FfiSearchResults? = null,
    val isSearching: Boolean = false,
    val isSearchingRemote: Boolean = false,
    val remoteSearchError: String? = null,
    val trackAcquireStates: Map<String, TrackAcquireState> = emptyMap(),
    val ownedRemoteTrackIds: Map<String, String> = emptyMap(),
    /** What the Transfers list says of the catalog songs on the screen, by [acquireTrackKey]. */
    val listedSongs: Map<String, FfiTransferState> = emptyMap(),
    /** The [albumDownloadKey] of the catalog album on the screen while songs of it do not show. */
    val missedAlbum: String? = null,
    val albumDownloadStates: Map<String, AlbumDownloadState> = emptyMap(),
    // Library
    val libraryCategory: LibraryCategory = LibraryCategory.PLAYLISTS,
    val playlists: List<FfiPlaylist> = emptyList(),
    val artists: List<FfiArtist> = emptyList(),
    val albums: List<FfiAlbum> = emptyList(),
    val libraryTracks: List<FfiTrack> = emptyList(),
    val libraryTracksTotal: Long = 0L,
    val libraryTracksNextOffset: Int = 0,
    val libraryTracksHasMore: Boolean = false,
    val libraryTracksStatus: LibraryTracksStatus = LibraryTracksStatus(),
    val libraryTrackSort: FfiTrackSort = FfiTrackSort.TITLE,
    val libraryTrackSortAsc: Boolean = true,
    val libraryTrackQuery: String = "",
    val starredTracks: List<FfiTrack> = emptyList(),
    val favorites: FavoritesStatus = FavoritesStatus(),
    val libraryInsights: FfiLibraryInsights? = null,
    val libraryInsightsFailed: Boolean = false,
    val discoveryTracks: List<FfiDiscoveryTrack> = emptyList(),
    val offlineTrackIds: Set<String> = emptySet(),
    val offlineTracks: List<FfiTrack> = emptyList(),
    val pinnedTargets: List<FfiPinState> = emptyList(),
    val pinningTargets: Map<FfiPinTarget, PinDownloadProgress> = emptyMap(),
    val unpinningTargets: Set<FfiPinTarget> = emptySet(),
    val cacheStats: FfiCacheStats? = null,
    val downloadSettingsError: String? = null,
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
    /** The controlled device as it was last seen, while it cannot be reached. */
    val awayDevice: FfiConnectDevice? = null,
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
    /** The items the server was asked to stop. */
    val stoppingTransfers: Set<String> = emptySet(),
    /** By item. */
    val transferRefusals: Map<String, TransferRefusal> = emptyMap(),
    val discardReview: DiscardReviewUiState? = null,
    val showChangePasswordDialog: Boolean = false,
    val passwordChangeInFlight: Boolean = false,
    val passwordChangeError: String? = null,
    val showCultureEditor: Boolean = false,
    val showAllMomentsSheet: Boolean = false,
    val showTimeCapsulesSheet: Boolean = false,
    val inlineMixPreview: InlineMixPreviewUi? = null,
    val selectedContainer: ContainerDetailUi? = null,
    val selectedMixDetail: MixDetailUi? = null,
    val refreshingMixSlug: String? = null,
    val albumEditions: AlbumEditionsUi? = null,
    val addToPlaylist: PlaylistAddition? = null,
    val playlistMutationInFlight: Boolean = false,
    val deletingPlaylistId: String? = null,
    val remoteAlbumDetail: RemoteAlbumDetailUi? = null,
    val remoteArtistDetail: RemoteArtistDetailUi? = null,
    val songRemoval: SongRemovalUi? = null,
    val albumDeletion: AlbumDeletionUi? = null,
    val undoNotice: UndoNotice? = null,
    /** Songs with one star that can still be taken back. */
    val waitingOneStars: Set<String> = emptySet(),
    val oneStar: OneStarUi = OneStarUi(),
    /** The settings were opened for the switch of one-star deletion. */
    val settingsAtOneStar: Boolean = false,
    /** Songs whose removal can still be taken back or is on its way. */
    val removals: List<PendingDropAction> = emptyList(),
    /** A song that is dropped for good while the controlled device still shows it. */
    val droppedThere: String? = null,
    /** Kept here or on another device. A player that has not heard of it still says that they wait. */
    val keptSongs: Set<String> = emptySet(),
    val saveQueue: SaveQueueUi? = null,
    val shareSheet: ShareSheetUiState? = null,
    val shareHistory: ShareHistoryUiState = ShareHistoryUiState(),
    val acceptShares: Boolean? = null,
    val acceptSharesLoading: Boolean = false,
    val acceptSharesSaving: Boolean = false,
    val acceptSharesError: String? = null,
    val unreadNotificationCount: Int = 0,
    val notificationsInbox: NotificationsInboxUiState = NotificationsInboxUiState(),
    val sharedBatch: SharedBatchUiState = SharedBatchUiState(),
    val foregroundShareBanner: ForegroundShareBannerUi? = null,
    val shareNotificationsEnabled: Boolean = true,
    val shareNotificationPreferenceLoaded: Boolean = false,
    val notice: UiNotice? = null,
) {
    val snackbarMessage: String? get() = notice?.message
    val isAdmin: Boolean get() = config.isAdmin
    val controlledDevice: FfiConnectDevice?
        get() = awayDevice ?: controlledDeviceId?.let { id ->
            connectState?.takeIf { it.connected }?.devices?.firstOrNull { it.deviceId == id }
        }
    val controlledSnapshot: FfiPlaybackSnapshot?
        get() {
            if (awayDevice != null) return awayDevice.snapshot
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
        get() = playbackShown.let { if (it.currentTrackId in waitingOneStars) it.copy(userRating = 1) else it }
    private val playbackShown: MediaPlaybackUiState
        get() {
            val dev = controlledDevice ?: return playback.withKept(keptSongs)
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
                durationMs = snap?.durationMs?.toLong()?.takeIf { it > 0L }
                    ?: ((details?.durationSecs ?: 0L) * 1_000L),
                queueTrackIds = queueIds,
                currentIndex = activeRow,
                isPendingDiscovery = snap?.isPendingDiscovery ?: (discInfo != null),
                activePlay = snap?.activePlay?.takeIf { it.songId == snap.songId },
                isStarred = details?.starred ?: snap?.starred ?: false,
                userRating = details?.userRating?.toInt() ?: snap?.rating?.toInt() ?: 0,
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
                notice = null,
            ).withKept(keptSongs)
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
        get() = (if (isRemoteControlling) remoteDiscoveryInfo else currentDiscoveryInfo)
            ?.takeUnless { it.songId in keptSongs }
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
                val snapshot = controlledSnapshot
                val firstSlot = snapshot?.let { remoteQueueBaseOffset(it) - it.queueWindowStart.toInt() } ?: 0
                return tracks.mapIndexed { idx, track ->
                    val slot = firstSlot + idx
                    QueueTrack(
                        index = idx,
                        track = track,
                        displayIndex = idx,
                        isEndless = snapshot != null &&
                            snapshot.queueSongIds.getOrNull(slot) == track.id &&
                            snapshot.queueEndless.getOrNull(slot) == true,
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
    val activeAcquisitionsCount: Int
        get() = trackAcquireStates.values.count { it is TrackAcquireState.InFlight } +
            albumDownloadStates.values.count { it is AlbumDownloadState.InFlight }
    val activeTransfersCount: Int
        get() {
            val snap = transferSnapshot
            val activeSnapshotBatches = snap?.groups
                ?.filter { it.activeCount > 0u }
                ?.mapNotNull { it.batchId }
                ?.toSet()
                ?: emptySet()
            val activeSnapshotKeys = snap?.items
                ?.filter { it.isActive }
                ?.flatMap { item ->
                    listOfNotNull(
                        item.id.takeIf { it.isNotBlank() },
                        item.item.takeIf { it.isNotBlank() },
                    )
                }
                ?.toSet()
                ?: emptySet()
            val extraTracks = trackAcquireStates.values.count {
                it is TrackAcquireState.InFlight &&
                    (it.batchId == null || it.batchId !in activeSnapshotBatches) &&
                    (it.jobId == null || it.jobId !in activeSnapshotKeys) &&
                    it.trackedTransferKeys.none { key -> key in activeSnapshotKeys }
            }
            val extraAlbums = albumDownloadStates.values.count {
                it is AlbumDownloadState.InFlight &&
                    (it.batchId == null || it.batchId !in activeSnapshotBatches) &&
                    it.trackedTransferKeys.none { key -> key in activeSnapshotKeys }
            }
            return (snap?.activeCount?.toInt() ?: 0) + extraTracks + extraAlbums
        }

    fun effectiveTrackAcquireState(match: FfiOnlineTrackMatch): TrackAcquireState? {
        val key = acquireTrackKey(match)
        val explicit = trackAcquireStates[key]
        if (explicit is TrackAcquireState.InFlight || explicit is TrackAcquireState.InLibrary) {
            return explicit
        }
        val ownedId = ownedRemoteTrackIds[key]
        if (!ownedId.isNullOrBlank()) {
            return TrackAcquireState.InLibrary(ownedId)
        }
        when (listedSongs[key]) {
            FfiTransferState.NEEDS_ATTENTION, FfiTransferState.NEEDS_MATCH ->
                return explicit as? TrackAcquireState.NeedsAttention ?: TrackAcquireState.NeedsAttention()
            FfiTransferState.IMPORTED -> return TrackAcquireState.Imported
            else -> Unit
        }
        val download = (explicit as? TrackAcquireState.NeedsAttention)?.download
        val isOffTheList = download != null &&
            transferSnapshot?.connected == true && transferSnapshot.itemsOf(download).isEmpty()
        return explicit.takeUnless { isOffTheList }
    }

    fun effectiveAlbumDownloadState(album: FfiOnlineAlbumMatch): AlbumDownloadState? {
        val key = albumDownloadKey(album)
        val explicit = albumDownloadStates[key]
        if (key == missedAlbum && explicit !is AlbumDownloadState.InFlight) {
            return explicit as? AlbumDownloadState.NeedsAttention ?: AlbumDownloadState.NeedsAttention()
        }
        val download = when (explicit) {
            is AlbumDownloadState.NeedsAttention -> explicit.download
            is AlbumDownloadState.Imported -> explicit.download
            else -> null
        }
        val isOffTheList = download != null &&
            transferSnapshot?.connected == true && transferSnapshot.groupOf(download) == null
        val localMatch = findMatchingLocalAlbum(albums, album.artist, album.title)
            ?.let { AlbumDownloadState.InLibrary(albumId = it.id) }
        if (explicit is AlbumDownloadState.Imported && localMatch != null) return localMatch
        return if (explicit != null && !isOffTheList) explicit else localMatch
    }

    /** The catalog songs on the screen. */
    internal val catalogSongs: List<FfiOnlineTrackMatch>
        get() = searchResults?.onlineTracks.orEmpty() +
            remoteArtistDetail?.detail?.topTracks.orEmpty() +
            remoteAlbumDetail?.let { detail ->
                detail.tracks.map { if (it.album.isBlank()) it.copy(album = detail.album.title) else it }
            }.orEmpty()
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
        return contextualMixes.filter { it.isPreparing }.ofPlaylist(playlist.id)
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
                existingMixPlaylists.none { listOf(mix).ofPlaylist(it.id) != null }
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
class MainViewModel @JvmOverloads constructor(
    application: Application,
    internal var apiClient: SoulbeetApiClient = SoulbeetApiClient(),
    preferencesStore: AppPreferencesStore? = null,
) : AndroidViewModel(application) {

    /** Ties what is kept for the open pages to them: both end with the app. */
    internal val startId = java.util.UUID.randomUUID().toString()
    private val soulbeetApp: SoulbeetApplication? = application as? SoulbeetApplication
    private val appContext = application.applicationContext
    private val appScope: CoroutineScope =
        soulbeetApp?.appScope ?: CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val prefsStore: AppPreferencesStore =
        preferencesStore ?: soulbeetApp?.preferencesStore ?: AppPreferencesStore(appContext)
    internal var shareNotificationStateStore: ShareNotificationStateStore =
        soulbeetApp?.shareNotificationStateStore ?: ShareNotificationStateStore(appContext)
    private val discoveryCache = DiscoveryCacheStore(application)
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
    internal val tvConnectEvents = connectController.tvConnect?.events ?: emptyFlow()
    val artAuthority: String = CoverArtContentProvider.authorityFor(appContext)

    private val _uiState = MutableStateFlow(
        AppUiState(
            config = PersistedAppConfig(
                oledMode = AppPreferencesStore.readOledModeSync(application),
                localePreference = LocalizedContext.readSavedLocaleTag(application),
            ),
        ),
    )
    val uiState: StateFlow<AppUiState> = _uiState.asStateFlow()
    private val _discoveryHistory = MutableStateFlow(DiscoveryHistoryState())
    val discoveryHistory: StateFlow<DiscoveryHistoryState> = _discoveryHistory.asStateFlow()
    private var historyJob: Job? = null
    private var historyRefreshPending = false

    private val _controlledDeviceId = MutableStateFlow<String?>(null)
    val controlledDeviceId: StateFlow<String?> = _controlledDeviceId.asStateFlow()

    private val _effectivePlaybackPositionMs = MutableStateFlow(0L)
    val playbackPositionMs: StateFlow<Long> = _effectivePlaybackPositionMs.asStateFlow()

    private val cachePolicyMutex = Mutex()
    private val sessionGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val signInAttempts = java.util.concurrent.atomic.AtomicInteger(0)
    private var resumeJob: Job? = null
    private var insightsJob: Job? = null
    private val resumeRevision = java.util.concurrent.atomic.AtomicLong()

    private val heartPresses = HeartPresses()
    private val librarySnapshotGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val localeChangeGen = java.util.concurrent.atomic.AtomicLong(0L)
    internal var localePreferenceJob: Job? = null
    internal var disconnectSessionJob: Job? = null

    private val hiddenTriageIds = MutableStateFlow<Set<String>>(emptySet())
    internal var mediaRepository: SoulbeetMediaRepository = SoulbeetMediaRepository.shared
    internal var coreClientProvider: () -> CoreClient? = { SoulbeetCoreProvider.getOrNull() }
    internal var queueCuts: QueueCuts = mediaBridge
    internal var createPlaylistRequest: suspend (PersistedAppConfig, String, List<String>) -> Result<String> =
        { config, name, songIds ->
            apiClient.createPlaylist(config = config, name = name, songIds = songIds).map { it.name }
        }
    internal var openCoreAction: suspend (PersistedAppConfig) -> CoreClient =
        { SoulbeetCoreProvider.open(it.toFfiClientConfig(appContext), prefsStore.audioStorage) }
    internal var removeTrackFromQueueAction: (String) -> Unit = { mediaBridge.removeTrackFromQueue(it) }
    internal var removeUpcomingTrackFromQueueAction: (String) -> Unit = {
        mediaBridge.removeUpcomingTrackFromQueue(it)
    }
    internal var skipNextAction: () -> Unit = { mediaBridge.skipNext() }
    internal var enqueueTracksNextLocalAction: (List<FfiTrack>, Set<String>, String?) -> Unit =
        { tracks, offlineIds, label -> mediaBridge.enqueueNext(tracks, offlineIds, label) }
    internal var enqueueTracksLastLocalAction: (List<FfiTrack>, Set<String>, String?) -> Unit =
        { tracks, offlineIds, label -> mediaBridge.enqueueLast(tracks, offlineIds, label) }
    internal var remoteCommandSender: (FfiConnectCommand) -> Unit = { sendRemoteCommand(it) }
    private val remoteCommands = RemoteCommands(viewModelScope, { ioDispatcher }, { coreClientProvider() })
    internal var scheduleShareNotificationWorkAction: () -> Unit =
        { ShareNotificationWorkScheduler.schedulePeriodic(appContext) }
    internal var cancelShareNotificationWorkAction: () -> Unit =
        { ShareNotificationWorkScheduler.cancel(appContext) }
    internal var startKeptDownloadsAction: () -> Unit = { SoulbeetWorkScheduler.enqueueManualPins(appContext) }
    internal var setOfflineOnlyPrefAction: suspend (Boolean) -> Unit =
        { prefsStore.setOfflineOnly(it) }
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
    internal val libraryTracks = LibraryTracksController(
        viewModelScope,
        dispatcher = { ioDispatcher },
        coreProvider = { coreClientProvider() },
        state = _uiState,
        play = ::playLibraryTracks,
        sync = { triggerManualSync(aboveTracks = true) },
    )

    /** Every start and every change of the queue passes here, on this phone or on a device it controls. */
    private val musicChosen: () -> Unit = {
        if (_controlledDeviceId.value != null) deviceMusic.chosenFromHere(System.currentTimeMillis())
        otherMusicPlays()
    }
    private val musicChoices = java.util.concurrent.atomic.AtomicLong(0L)
    private val deviceMusic = DeviceMusic()

    private fun otherMusicPlays() {
        libraryTracks.dropQueue()
        musicChoices.incrementAndGet()
    }

    /** Compare two of them around a wait: once they differ, the listener has moved on meanwhile. */
    internal fun musicChoice(): Pair<Long, String?> = musicChoices.get() to _controlledDeviceId.value

    internal val discoveryMixEditor = DiscoveryMixEditor(
        viewModelScope,
        dispatcher = { ioDispatcher },
        coreProvider = { coreClientProvider() },
        online = { uiState.value.config.run { isConfigured && !offlineOnly } },
    )
    private var localSearchJob: Job? = null
    private var remoteSearchJob: Job? = null
    private val localSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val remoteSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var remoteAlbumJob: Job? = null
    private val remoteAlbumGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var remoteArtistJob: Job? = null
    private val remoteArtistGen = java.util.concurrent.atomic.AtomicLong(0L)
    private data class BufferedAutoDownloadEvent(
        val event: FfiAutoDownloadEvent,
        val receivedAtMs: Long,
    )

    private val albumDownloadJobs = ConcurrentHashMap<String, Job>()
    private val acquireRequestJobs = ConcurrentHashMap<String, Job>()
    private val localAcquireRequestIds = ConcurrentHashMap.newKeySet<String>()
    private val pendingAutoDownloadEvents = ConcurrentHashMap<String, MutableList<BufferedAutoDownloadEvent>>()
    val sourcePicks = SourcePicks(viewModelScope) { of, songs -> _uiState.update { it.downloading(of, songs) } }
    private var lastForegroundedAtMs: Long = System.currentTimeMillis()
    private var lastObservedDomainRefreshEpoch: Long = 0L
    private var lastObservedNotificationsRefreshEpoch: Long = 0L
    @Volatile
    internal var pendingShareRoute: IncomingRoute? = null
    private var pendingDeepLinkSaveJob: Job? = null
    private var notificationsFetchJob: Job? = null
    private val notificationsFetchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var sharedBatchJob: Job? = null
    private val sharedBatchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var sharedBatchActionJob: Job? = null
    private val sharedBatchActionGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var sharedBatchPollJob: Job? = null
    private var foregroundBannerJob: Job? = null
    private var bannerClearJob: Job? = null
    private var discoveryMetaJob: Job? = null
    private var discoverRefreshJob: Job? = null
    private val discoverRefreshGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var freshLocationMixesJob: Job? = null
    private var mixesBoundaryTimerJob: Job? = null
    private var coreDomainSyncJob: Job? = null
    private var manualSyncJob: Job? = null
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
    private val refreshMixGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var containerDetailJob: Job? = null
    private var songGuardPreviewJob: Job? = null
    private var albumGuardPreviewJob: Job? = null
    private val albumGuardPreviewGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val containerDetailGeneration = java.util.concurrent.atomic.AtomicLong(0L)
    private var activeTrackDetailsJob: Job? = null
    private val activeTrackDetailsGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var remotePositionTickerJob: Job? = null
    private var missingDeviceJob: Job? = null
    private var remoteSnapshotReceivedWallMs: Long? = null
    private var lastRemoteSnapshotKey: String? = null
    private var optimisticRemoteSeek: Pair<Long, Long>? = null
    private var userDismissedRemoteAutoForDeviceId: String? = null
    internal var phoneQueueChecked = false
    private var automaticRemote = false
    private val remoteSnapshotHydrator = RemoteSnapshotHydrator(
        scope = viewModelScope,
        ioDispatcher = Dispatchers.IO,
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        isStillControlled = { expectedId -> _controlledDeviceId.value == expectedId },
        onApplyImmediateQueue = { immediateQueue ->
            _uiState.update { it.copy(remoteQueueTracks = immediateQueue.withKept(it.keptSongs)) }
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
            _uiState.update { it.withLibraryAnswer(trackDetail, discoveryInfo, enrichedQueue) }
        },
    )
    private var transferSyncJob: Job? = null
    private val pendingImportedTitles = mutableListOf<String>()
    private var coverArtWarmJob: Job? = null
    private var lyricsJob: Job? = null
    private var lyricsFetchSeq: Long = 0L
    private val pinOperationJobs = ConcurrentHashMap<FfiPinTarget, Job>()
    private val pinLabels = ConcurrentHashMap<FfiPinTarget, String>()

    private val shareController = ShareController(
        scope = viewModelScope,
        readState = { _uiState.value },
        updateState = { transform -> _uiState.update(transform) },
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        onNotice = { msg, isError -> showNotice(msg, isError = isError) },
    )

    private val transferCleanupController = TransferCleanupController(
        scope = viewModelScope,
        readState = { _uiState.value },
        updateState = { transform -> _uiState.update(transform) },
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        onDiscarded = { title, deleted ->
            val resources = LocalizedContext.wrapSaved(appContext).resources
            showNotice(
                if (deleted == 0) {
                    resources.getString(R.string.downloads_discard_none_done, title)
                } else {
                    resources.getQuantityString(R.plurals.downloads_discard_done, deleted, deleted)
                },
            )
        },
        text = ::savedLanguageString,
        onRefused = { reason -> showNotice(reason, isError = true) },
    )

    private val transferImportController = TransferImportController(
        scope = viewModelScope,
        readState = { _uiState.value },
        updateState = { transform -> _uiState.update(transform) },
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        text = ::savedLanguageString,
        onRefused = { reason -> showNotice(reason, isError = true) },
    )

    private fun savedLanguageString(id: Int, vararg args: Any): String =
        LocalizedContext.wrapSaved(appContext).getString(id, *args)

    private val devicePairingController = DevicePairingController(apiClient = apiClient)
    val pairingState: StateFlow<DevicePairingUiState> = devicePairingController.state

    // Its last request can come after this screen is gone.
    private val linkDeviceController = LinkDeviceController(appScope + Dispatchers.Main.immediate)
    val linkDeviceState: StateFlow<LinkDeviceState?> = linkDeviceController.state

    private val nativeOidcController = NativeOidcController(
        apiClient = apiClient,
        savePendingFlow = { flow ->
            prefsStore.savePendingOidcFlow(
                serverUrl = flow.serverUrl,
                codeVerifier = flow.codeVerifier,
                clientState = flow.clientState,
                createdAtMs = flow.createdAtMs,
            )
        },
        readPendingFlow = { prefsStore.readPendingOidcFlow() },
        clearPendingFlow = { prefsStore.clearPendingOidcFlow() },
    )
    val oidcState: StateFlow<NativeOidcUiState> = nativeOidcController.state

    private val shareCaptureController = ShareCaptureController(apiClient = apiClient)
    val shareCaptureState: StateFlow<ShareCaptureUiState> = shareCaptureController.state

    private val vibeStudioController = VibeStudioController(
        apiClient = apiClient,
        scope = viewModelScope,
        onMixesMutated = { refreshDiscoverNow() },
    )
    val vibeStudioState: StateFlow<VibeStudioUiState> = vibeStudioController.state

    private val undoHost = UndoHost(timerScope = viewModelScope, commitScope = appScope)
    private val oneStarRatings = OneStarRatings(undoHost)
    private val oneStarController = OneStarController(
        scope = viewModelScope,
        read = { _uiState.value.oneStar },
        update = { change -> _uiState.update { it.copy(oneStar = change(it.oneStar)) } },
        coreProvider = { coreClientProvider() },
        dispatcher = { ioDispatcher },
    )
    private val waitingRemovals = soulbeetApp?.waitingRemovals ?: WaitingRemovalStore(application)
    private val settling = Mutex()

    /** Nobody sees the notices of this one any more. What it has begun still ends. */
    @Volatile
    private var isClosed = false
    private var nextQueueUndo = 0L

    init {
        mediaBridge.onMusicChosen = musicChosen
        SoulbeetMediaRepository.shared.onMusicChosen = musicChosen
        mediaBridge.connect()
        viewModelScope.launch {
            val offline = SoulbeetMediaRepository.shared.playbackState.map { it.offlineOnly }.distinctUntilChanged()
            combine(mediaBridge.isConnected, SoulbeetCoreProvider.clients, offline) { connected, core, _ ->
                core.takeIf { connected }
            }.collectLatest { core ->
                phoneQueueChecked = false
                if (core == null) return@collectLatest
                phoneQueueChecked = mediaBridge.restorePhoneQueue()
                _uiState.value.connectState?.let(::onConnectStateUpdated)
            }
        }

        // Observe persisted preferences (OLED, Offline Only, Auto secondary action, recent searches).
        viewModelScope.launch {
            var previousConfig: PersistedAppConfig? = null
            prefsStore.configFlow.collectLatest { cfg ->
                val prev = previousConfig
                previousConfig = cfg
                _uiState.update {
                    it.copy(
                        config = if (localePreferenceJob?.isActive == true) {
                            cfg.copy(localePreference = it.config.localePreference)
                        } else cfg,
                        liveWeatherLocationEnabled = cfg.liveWeatherLocationEnabled,
                    )
                }
                vibeStudioController.onConnectionChanged(cfg)
                if (prev?.deviceId != cfg.deviceId && cfg.deviceId.isNotBlank()) {
                    _uiState.value.connectState?.let { onConnectStateUpdated(it) }
                }
                SoulbeetMediaRepository.shared.setOfflineOnly(cfg.offlineOnly)
                SoulbeetMediaRepository.shared.setLibrarySecondaryAction(cfg.librarySecondaryAction)
                SoulbeetMediaRepository.shared.setQualityProfileKey(cfg.qualityProfileKey)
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

        soulbeetApp?.listeningHistory?.let { history ->
            viewModelScope.launch {
                history.revision.collect { refreshResume(sync = false) }
            }
        }

        // Observe shared playback state from SoulbeetMediaLibraryService.
        viewModelScope.launch {
            SoulbeetMediaRepository.shared.playbackState.collectLatest { pb ->
                val prevState = _uiState.value
                val prev = prevState.playback
                val trackChanged = pb.currentTrackId != prev.currentTrackId
                val queueChanged = pb.queueTrackIds != prev.queueTrackIds

                val localStarted = (pb.isPlaying && !prev.isPlaying) || (pb.playWhenReady && !prev.playWhenReady)
                if (_controlledDeviceId.value != null && (localStarted || (automaticRemote && pb.hasLocalSession()))) {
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
                if (!trackChanged && pb.isStarred && !prev.isStarred) pb.currentTrackId?.let(::endUndoOfHeartSetAgain)

                if (trackChanged || queueChanged) {
                    loadActiveTrackDetails(
                        pb = pb,
                        trackChanged = trackChanged,
                        queueChanged = queueChanged,
                    )
                } else {
                    // Kept or loved on the lock screen, in the car or in the widget.
                    val decided = !pb.isPendingDiscovery &&
                        (prev.isPendingDiscovery || pb.isStarred != prev.isStarred)
                    _uiState.update { state ->
                        val patched = if (decided) {
                            patchTrackAcrossUiState(
                                state = state, songId = pb.currentTrackId.orEmpty(),
                                starred = pb.isStarred, rating = null, kept = true, dropped = false,
                            )
                        } else {
                            state
                        }
                        patched.copy(playback = pb)
                    }
                }
            }
        }

        viewModelScope.launch {
            SoulbeetMediaRepository.shared.skippedToSaved.collect { title ->
                showNotice(LocalizedContext.wrapSaved(appContext).getString(MediaR.string.player_skipped_to_saved, title))
            }
        }

        // The widget shows and controls the same device as the player of the app.
        viewModelScope.launch {
            _uiState.map { if (it.isRemoteControlling) it.effectivePlayback.copy(positionMs = 0L) else null }
                .distinctUntilChanged()
                .collect { there ->
                    ControlledPlayer.show(
                        there?.let { ControlledPlayer(it, ::togglePlayPause, ::skipNext, decisions::decide) },
                    )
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
                val line = _uiState.value.transferSnapshot?.connected
                _uiState.update { it.withTransfers(snap) }
                if (snap?.connected != line) oneStarController.adopt()
                if (snap != null) {
                    reconcileAcquisitionsFromTransferSnapshot(snap)
                }
            }
        }
        viewModelScope.launch {
            _uiState
                .map { Triple(it.catalogSongs, it.remoteAlbumDetail, it.transferSnapshot?.groups) }
                .distinctUntilChanged()
                .collectLatest { (songs, detail, _) -> findOnTransfersList(songs, detail) }
        }
        viewModelScope.launch {
            connectController.isConnectingTransfersWs.collect { connecting ->
                _uiState.update { it.copy(isConnectingTransfersWs = connecting) }
            }
        }
        viewModelScope.launch {
            ManualPinDownloads.savedTracks.collect { ids ->
                _uiState.update { it.copy(offlineTrackIds = it.offlineTrackIds + ids) }
            }
        }
        viewModelScope.launch {
            var previous = ManualPinDownloads.progress.value
            ManualPinDownloads.progress.collect { progress ->
                _uiState.update { state ->
                    val pins = state.pinnedTargets.mapTo(HashSet()) { it.target }
                    val active = progress.filterKeys { it in pins && it !in state.unpinningTargets }
                    val launching = state.pinningTargets.filterKeys { pinOperationJobs.containsKey(it) }
                    state.copy(pinningTargets = launching + active)
                }
                val finished = previous.keys - progress.keys
                val paused = progress.filter { (target, status) ->
                    status.storageLimitReached && previous[target]?.storageLimitReached != true
                }
                if (paused.keys.any(pinLabels::containsKey)) {
                    showNotice(
                        LocalizedContext.wrapSaved(appContext).getString(R.string.android_settings_storage_full),
                        isError = true,
                    )
                }
                for (target in finished) {
                    val label = pinLabels.remove(target) ?: continue
                    if (isPinned(target)) showOfflineNotice(R.string.library_offline_ready_toast, label)
                }
                val stopped = previous.any { (target, status) ->
                    status.phase == PinDownloadPhase.DOWNLOADING &&
                        progress[target]?.phase != PinDownloadPhase.DOWNLOADING
                }
                if (finished.isNotEmpty() || stopped || paused.isNotEmpty()) refreshLibrarySnapshot()
                previous = progress
            }
        }
        viewModelScope.launch {
            connectController.cacheStats.collect { stats ->
                if (stats != null) {
                    _uiState.update { it.copy(cacheStats = stats) }
                }
            }
        }
        // Catch up if this ViewModel was recreated while Transfers WS was already connected and
        // received domain revisions or changes before our SharedFlow collector attached.
        lastObservedDomainRefreshEpoch = connectController.pendingDomainRefreshEpoch.value
        lastObservedNotificationsRefreshEpoch = connectController.pendingNotificationsRefreshEpoch.value
        viewModelScope.launch {
            shareNotificationStateStore.notificationsEnabledFlow
                .catch {
                    _uiState.update { it.copy(shareNotificationPreferenceLoaded = false) }
                }
                .collect { enabled ->
                    _uiState.update { it.copy(shareNotificationsEnabled = enabled, shareNotificationPreferenceLoaded = true) }
                }
        }
        viewModelScope.launch {
            connectController.pendingNotificationsRefreshEpoch.collect { epoch ->
                if (epoch > lastObservedNotificationsRefreshEpoch) {
                    lastObservedNotificationsRefreshEpoch = epoch
                    val snap = _uiState.value
                    if (!snap.isBooting && snap.config.isConfigured && !snap.config.offlineOnly) {
                        refreshNotifications(forceList = snap.notificationsInbox.isOpen)
                    }
                }
            }
        }
        val existingRevs = connectController.lastRevisionsSync.value
        if (existingRevs != null) {
            lastServerEpoch = existingRevs.serverEpoch
            appliedRevisions = existingRevs.revisions
        }
        viewModelScope.launch {
            SoulbeetApplication.isAppInForeground.collect { seen ->
                if (!seen) return@collect
                // What was left for somebody to see.
                val state = _uiState.value
                if (state.showLyricsPanel && !state.lyricsFetched) setShowLyricsPanel(true)
                // It also tells what the server refused meanwhile.
                refreshOutboxAndCacheStats()
                if (state.config.isConfigured) settleWaitingRemovals(state.config)
            }
        }
        viewModelScope.launch {
            connectController.events.collect { event ->
                when (event) {
                    is ConnectControllerEvent.SyncCompleted -> {
                        setFavoritesOutdated(false)
                        libraryTracks.synced()
                        refreshLibrarySnapshot()
                    }
                    is ConnectControllerEvent.OutboxDrained -> refreshOutboxAndCacheStats()
                    is ConnectControllerEvent.TransferImported -> onTransferImportedDebounced(event.title)
                    is ConnectControllerEvent.RevisionsSync -> onRevisionsSync(event.serverEpoch, event.revisions)
                    is ConnectControllerEvent.DomainChanged -> {
                        lastObservedDomainRefreshEpoch = maxOf(
                            lastObservedDomainRefreshEpoch,
                            connectController.pendingDomainRefreshEpoch.value,
                        )
                        onDomainChanged(
                            domain = event.domain,
                            rev = event.rev,
                            curationPatch = event.curationPatch,
                            resourceId = event.resourceId,
                        )
                    }
                    is ConnectControllerEvent.AcquireAndPlay -> onAcquireAndPlayEvent(event.event)
                    is ConnectControllerEvent.AutoDownload -> onAutoDownloadEvent(event.event)
                    is ConnectControllerEvent.NotificationReceived -> {
                        lastObservedNotificationsRefreshEpoch = maxOf(
                            lastObservedNotificationsRefreshEpoch,
                            connectController.pendingNotificationsRefreshEpoch.value,
                        )
                        onForegroundNotificationReceived(event.notification, event.rev)
                    }
                    is ConnectControllerEvent.TransferEventsLagged -> {
                        lastObservedDomainRefreshEpoch = maxOf(
                            lastObservedDomainRefreshEpoch,
                            connectController.pendingDomainRefreshEpoch.value,
                        )
                        scheduleCoreDomainSync(delayMs = 0L)
                    }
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
            undoHost.notice.collect { notice ->
                _uiState.update { it.copy(undoNotice = notice) }
            }
        }
        viewModelScope.launch {
            oneStarRatings.waiting.collect { waiting -> _uiState.update { it.copy(waitingOneStars = waiting) } }
        }
        viewModelScope.launch {
            var before = emptySet<String>()
            queueCuts.openCuts.collect { open ->
                (before - open).filter { it.startsWith(UNDO_QUEUE) }.forEach(undoHost::withdraw)
                before = open
            }
        }
        viewModelScope.launch {
            _uiState.map { it.isRemoteControlling }.distinctUntilChanged().collect { remote ->
                if (remote) undoHost.withdrawGroup(UNDO_QUEUE)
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
                    withContext(ioDispatcher) { SoulbeetCoreProvider.initializeOrNull() }
                } else {
                    null
                }
                if (core != null) {
                    syncActiveLocaleToCore(core, snapshotCfg.localePreference)
                    attachCoreListener(core)
                    refreshResume()
                    pushWeatherCoordinatesToCore(core, snapshotCfg)
                    refreshEndlessSettingsFromCore(core, replay = true)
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
                        libraryOpenFailed = it.config.isConfigured && !it.hasLoadedLibrarySnapshot && core == null,
                    )
                }
            }
            if (bootCompleted) {
                var shareNotifsEnabled = true
                if (snapshotCfg.isConfigured) {
                    viewModelScope.launch { settleWaitingRemovals(snapshotCfg) }
                    val switched = withContext(ioDispatcher) {
                        runCatching {
                            shareNotificationStateStore.ensureAccountScope(
                                serverUrl = snapshotCfg.serverUrl,
                                username = snapshotCfg.username,
                            )
                        }.getOrDefault(false)
                    }
                    if (switched) {
                        runCatching { ShareNotificationManager.cancelAllShareNotifications(appContext) }
                    }
                    shareNotifsEnabled = withContext(ioDispatcher) {
                        runCatching { shareNotificationStateStore.isNotificationsEnabled() }.getOrDefault(false)
                    }
                }
                if (snapshotCfg.isConfigured && !snapshotCfg.offlineOnly) {
                    refreshRemoteDiscoveryData(snapshotCfg)
                }
                val readyCore = core
                if (readyCore != null) {
                    connectWsIfOnline(readyCore, snapshotCfg)
                    if (snapshotCfg.isConfigured && !snapshotCfg.offlineOnly) {
                        if (shareNotifsEnabled) {
                            runCatching { scheduleShareNotificationWorkAction() }
                        } else {
                            runCatching { cancelShareNotificationWorkAction() }
                        }
                        scheduleCoreDomainSync(delayMs = 300L)
                        refreshNotifications(forceList = false)
                        viewModelScope.launch {
                            refreshBootstrapFromCore(
                                core = readyCore,
                                backfillRole = snapshotCfg.role.isBlank(),
                            )
                        }
                    } else if (snapshotCfg.isConfigured) {
                        runCatching { cancelShareNotificationWorkAction() }
                    }
                }
                if (snapshotCfg.isConfigured) {
                    consumePendingShareRouteIfReady(snapshotCfg)
                }
            }
        }
    }

    override fun onCleared() {
        isClosed = true
        stopDiscoveryProgressPolling()
        notificationsFetchJob?.cancel()
        sharedBatchJob?.cancel()
        sharedBatchPollJob?.cancel()
        foregroundBannerJob?.cancel()
        shareController.cancelAll()
        pinOperationJobs.values.forEach { it.cancel() }
        pinOperationJobs.clear()
        remotePositionTickerJob?.cancel()
        remotePositionTickerJob = null
        sourcePicks.clear()
        leaveRemovals(_uiState.value.config)
        linkDeviceController.close()
        SoulbeetMediaRepository.shared.setRemoteControlling(false)
        ControlledPlayer.show(null)
        if (mediaBridge.onMusicChosen === musicChosen) mediaBridge.onMusicChosen = null
        if (SoulbeetMediaRepository.shared.onMusicChosen === musicChosen) {
            SoulbeetMediaRepository.shared.onMusicChosen = null
        }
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

    private fun beginSignIn(place: SignInPlace) {
        _uiState.update { it.copy(connecting = place, failedSignIn = null) }
    }

    private fun signInFailed(place: SignInPlace, failure: SignInFailure) {
        if (place == SignInPlace.PAIRING) {
            devicePairingController.sessionFailed(failure)
            _uiState.update { it.copy(connecting = null) }
            return
        }
        val failed = FailedSignIn(place, failure, attempt = signInAttempts.incrementAndGet())
        _uiState.update { it.copy(connecting = null, failedSignIn = failed) }
    }

    /** The address a failure was about has been changed. */
    fun forgetSignInFailure() = _uiState.update { it.copy(failedSignIn = null) }

    fun forgetPairingFailure() = devicePairingController.forgetFailure()

    fun connectWithPassword(serverUrl: String, username: String, password: String) {
        if (_uiState.value.connecting != null) return
        beginSignIn(SignInPlace.PASSWORD)
        viewModelScope.launch {
            apiClient.login(serverUrl, username, password).fold(
                onSuccess = { login ->
                    completeSessionSetup(
                        place = SignInPlace.PASSWORD,
                        serverUrl = SoulbeetApiClient.normalizeBaseUrl(serverUrl),
                        authKind = login.authKind,
                        authToken = login.token,
                        username = login.username,
                        role = login.role,
                    )
                },
                onFailure = { signInFailed(SignInPlace.PASSWORD, SignInFailure.of(it)) },
            )
        }
    }

    fun connectWithToken(serverUrl: String, rawToken: String, isBearer: Boolean) {
        if (_uiState.value.connecting != null) return
        val parsed = SoulbeetApiClient.parseTokenInput(rawToken, defaultIsBearer = isBearer)
        val normalized = runCatching { SoulbeetApiClient.normalizeBaseUrl(serverUrl) }.getOrNull()
        if (normalized == null || parsed.token.isBlank()) {
            val failure = if (normalized == null) SignInFailure.Address else SignInFailure.Key
            signInFailed(SignInPlace.KEY, failure)
            return
        }
        beginSignIn(SignInPlace.KEY)
        viewModelScope.launch {
            completeSessionSetup(
                place = SignInPlace.KEY,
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
        place: SignInPlace,
        serverUrl: String,
        authKind: StoredAuthKind,
        authToken: String,
        username: String,
        role: String = "",
        preloadedNavidrome: FfiNavidromeCredentials? = null,
    ) {
        try {
            val baseSnapshot = prefsStore.getSnapshot()
            val candidateConfig = baseSnapshot.copy(
                serverUrl = serverUrl,
                authKind = authKind,
                authToken = authToken,
                username = username,
                role = role.ifBlank { baseSnapshot.role },
                navidrome = preloadedNavidrome ?: baseSnapshot.navidrome,
            )

            val localeGenBefore = localeChangeGen.get()
            var fetchedBootstrap = false
            var resolvedRoleFromBoot = role
            val (core, resolvedUserFromBoot, resolvedNavidrome) = withContext(Dispatchers.IO) {
                SoulbeetCoreProvider.clear(closeExisting = true)
                val opened = openCoreAction(candidateConfig)
                opened.setActiveLocale(
                    LocalizedContext.effectiveBcp47(appContext, candidateConfig.localePreference),
                )
                if (preloadedNavidrome != null && username.isNotBlank()) {
                    opened.setNavidromeCredentials(preloadedNavidrome)
                    Triple(opened, username, preloadedNavidrome)
                } else {
                    val boot = try {
                        opened.fetchBootstrap()
                    } catch (e: Exception) {
                        runCatching { opened.shutdown() }
                        SoulbeetCoreProvider.clear(closeExisting = true, markUnconfigured = true)
                        throw e
                    }
                    if (boot == null) {
                        runCatching { opened.shutdown() }
                        SoulbeetCoreProvider.clear(closeExisting = true, markUnconfigured = true)
                        throw IllegalStateException("Could not load your library details from the server. Try again.")
                    }
                    fetchedBootstrap = true
                    boot.navidrome?.let { opened.setNavidromeCredentials(it) }
                    if (resolvedRoleFromBoot.isBlank()) {
                        resolvedRoleFromBoot = if (boot.isAdmin) "admin" else "user"
                    }
                    Triple(opened, boot.username.ifBlank { username }, boot.navidrome)
                }
            }

            // Verified! Persist session + Navidrome credentials only now.
            val resolvedUser = resolvedUserFromBoot.ifBlank { username }
            val resolvedRole = resolvedRoleFromBoot.ifBlank { "user" }
            sessionGen.incrementAndGet()
            resetDiscoveryHistory()
            discoveryMixEditor.reset()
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
                        navidrome = resolvedNavidrome,
                        role = resolvedRole,
                    )
                    sessionSaved = true
                    runCatching { nativeOidcController.giveUp() }
                } catch (e: Exception) {
                    withContext(Dispatchers.IO) {
                        runCatching { core.shutdown() }
                        SoulbeetCoreProvider.clear(closeExisting = true, markUnconfigured = true)
                    }
                    throw e
                }

                attachCoreListener(core)
                runCatching {
                    SoulbeetWorkScheduler.schedulePeriodicSync(
                        context = appContext,
                        wifiOnlyAutoCache = baseSnapshot.wifiOnlyAutoCache,
                    )
                }.onFailure { err ->
                    android.util.Log.w("SoulbeetSync", "Failed to schedule periodic sync", err)
                }

                val savedConfig = candidateConfig.copy(
                    username = resolvedUser,
                    role = resolvedRole,
                    navidrome = resolvedNavidrome ?: candidateConfig.navidrome,
                )
                _uiState.update {
                    it.copy(
                        config = savedConfig,
                        connecting = null,
                        failedSignIn = null,
                        isSyncing = true,
                    )
                }
                devicePairingController.closeSheet()
                val syncSucceeded = withContext(Dispatchers.IO) {
                    pushWeatherCoordinatesToCore(core, savedConfig)
                    runCatching { SoulbeetWorkScheduler.syncLibrary(appContext, core) }.isSuccess
                }
                _uiState.update { it.copy(isSyncing = false) }
                if (fetchedBootstrap || syncSucceeded) {
                    reconcileLocaleFromCore(core, localeGenBefore)
                }
                if (syncSucceeded) {
                    mediaRepository.notifyMixesSynced()
                    warmCoverArtInBackground(core)
                }
                _uiState.update {
                    it.copy(
                        favorites = FavoritesStatus(linked = resolvedNavidrome != null, outdated = !syncSucceeded),
                    )
                }
                refreshLibrarySnapshot()
                refreshResume()
                refreshRemoteDiscoveryData(savedConfig)
                val switchedAccount = withContext(ioDispatcher) {
                    runCatching {
                        shareNotificationStateStore.ensureAccountScope(serverUrl, resolvedUser)
                    }.getOrDefault(false)
                }
                if (switchedAccount) {
                    runCatching { ShareNotificationManager.cancelAllShareNotifications(appContext) }
                }
                val shareNotifsEnabled = withContext(ioDispatcher) {
                    runCatching { shareNotificationStateStore.isNotificationsEnabled() }.getOrDefault(false)
                }
                if (!savedConfig.offlineOnly) {
                    if (shareNotifsEnabled) {
                        runCatching { scheduleShareNotificationWorkAction() }
                    } else {
                        runCatching { cancelShareNotificationWorkAction() }
                    }
                    refreshNotifications(forceList = false)
                } else {
                    runCatching { cancelShareNotificationWorkAction() }
                }
                refreshEndlessSettingsFromCore(core, replay = true)
                connectWsIfOnline(core, savedConfig)
                showNotice("Connected to Soulbeet")
                shareCaptureController.consumePendingAfterSignIn(savedConfig)
                consumePendingShareRouteIfReady(savedConfig)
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
            android.util.Log.w("SoulbeetSignIn", "Session setup failed: ${e.javaClass.simpleName}")
            _uiState.update { it.copy(isSyncing = false, isCompletingInitialSync = false) }
            val failure = when (val failure = SignInFailure.of(e)) {
                // No password was checked here, so none is blamed.
                SignInFailure.Credentials, SignInFailure.Refused ->
                    if (place == SignInPlace.KEY) SignInFailure.Key else SignInFailure.Unavailable
                else -> failure
            }
            signInFailed(place, failure)
        }
    }

    fun disconnectSession() {
        linkDeviceController.close()
        resumeJob?.cancel()
        val currentConfig = _uiState.value.config
        sessionGen.incrementAndGet()
        resetDiscoveryHistory()
        discoveryMixEditor.reset()
        manualSyncJob?.cancel()
        localePreferenceJob?.cancel()
        localePreferenceJob = null
        localeChangeGen.incrementAndGet()
        SoulbeetCoreProvider.getOrNull()?.let { core ->
            runCatching { core.setWeatherCoordinates(null, null) }
        }
        disconnectSessionJob = viewModelScope.launch {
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
            albumDownloadJobs.values.forEach { it.cancel() }
            albumDownloadJobs.clear()
            acquireRequestJobs.values.forEach { it.cancel() }
            acquireRequestJobs.clear()
            localAcquireRequestIds.clear()
            pendingAutoDownloadEvents.clear()
            sourcePicks.clear()
            lastObservedDomainRefreshEpoch = 0L
            lastObservedNotificationsRefreshEpoch = 0L
            pendingShareRoute = null
            val priorSaveDeepLinkJob = pendingDeepLinkSaveJob
            pendingDeepLinkSaveJob = null
            priorSaveDeepLinkJob?.cancel()
            notificationsFetchJob?.cancel()
            notificationsFetchJob = null
            notificationsFetchGen.incrementAndGet()
            sharedBatchJob?.cancel()
            sharedBatchJob = null
            sharedBatchGen.incrementAndGet()
            sharedBatchActionJob?.cancel()
            sharedBatchActionJob = null
            sharedBatchActionGen.incrementAndGet()
            sharedBatchPollJob?.cancel()
            sharedBatchPollJob = null
            foregroundBannerJob?.cancel()
            foregroundBannerJob = null
            containerDetailJob?.cancel()
            containerDetailJob = null
            containerDetailGeneration.incrementAndGet()
            mixDetailJob?.cancel()
            mixDetailJob = null
            mixDetailGen.incrementAndGet()
            albumGuardPreviewJob?.cancel()
            albumGuardPreviewJob = null
            albumGuardPreviewGen.incrementAndGet()
            runningAlbumDeletions.clear()
            libraryTracks.reset()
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
            automaticRemote = false
            SoulbeetMediaRepository.shared.setRemoteControlling(false)
            userDismissedRemoteAutoForDeviceId = null
            connectController.cancelDialJobs(clearConnectState = true)
            transferSyncJob?.cancel()
            transferSyncJob = null
            coverArtWarmJob?.cancel()
            coverArtWarmJob = null
            pinOperationJobs.values.forEach { it.cancel() }
            pinOperationJobs.clear()
            pinLabels.clear()
            ManualPinDownloads.clear()
            shareController.reset()
            pendingOriginDispatch = null
            _uiState.update {
                it.copy(
                    playbackOrigin = PlaybackOrigin.NonMix,
                    showSettingsSheet = false,
                    showNowPlayingSheet = false,
                    showConnectSheet = false,
                    controlledDeviceId = null,
                    awayDevice = null,
                    remoteTrackDetails = null,
                    remoteDiscoveryInfo = null,
                    remoteQueueTracks = emptyList(),
                    optimisticRemoteVolume = null,
                    optimisticRemoteMuted = null,
                    droppedThere = null,
                    keptSongs = emptySet(),
                    isConnectingConnectWs = false,
                    isConnectingTransfersWs = false,
                    isRefreshingDiscovery = false,
                    pinningTargets = emptyMap(),
                    unpinningTargets = emptySet(),
                )
            }
            // One star that waits for Undo could delete a file, so it is not among what is sent now.
            oneStarRatings.forgetAll()
            oneStarController.forget()
            val unsent = endRemovals(currentConfig)
            mediaRepository.setPendingDropTrackIds(emptySet())
            mediaBridge.cancelSleepTimer()
            mediaBridge.stopAndClear()
            SoulbeetMediaRepository.shared.clearActiveTrack()
            shareCaptureController.forget()
            vibeStudioController.resetForLogout()

            withContext(ioDispatcher) {
                // 1. Best-effort server logout
                runCatching { apiClient.logout(currentConfig) }

                // 2. Shutdown and release CoreClient + WS BEFORE clearing notification state/shade
                //    so an in-flight worker or WS callback cannot re-post after cleanup.
                SoulbeetCoreProvider.getOrNull()?.let { core ->
                    connectController.detachAndDisconnect(core)
                    runCatching { core.disconnectWs() }
                    runCatching { core.disconnectTransfersWs() }
                    runCatching { core.setSoulbeetAuth(org.soulbeet.core.FfiSoulbeetAuth.None) }
                    runCatching { core.shutdown() }
                }
                SoulbeetCoreProvider.clear(closeExisting = true, markUnconfigured = true)

                // 3. Cancel scheduled background sync, auto-cache, and share notification jobs
                runCatching {
                    val wm = WorkManager.getInstance(appContext)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_PERIODIC_SYNC)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_PERIODIC_AUTO_CACHE)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_IMMEDIATE_OUTBOX_DRAIN)
                    wm.cancelAllWorkByTag(SoulbeetWorkScheduler.TAG_OUTBOX_RETRY)
                    wm.cancelAllWorkByTag(DiscoveryPlayWorker.TAG)
                    wm.cancelUniqueWork(SoulbeetWorkScheduler.WORK_MANUAL_PINS)
                    wm.cancelAllWorkByTag(SoulbeetWorkScheduler.TAG_PIN_RETRY)
                }
                runCatching { cancelShareNotificationWorkAction() }
                runCatching { ShareNotificationManager.cancelAllShareNotifications(appContext) }
                runCatching { priorSaveDeepLinkJob?.join() }
                runCatching { shareNotificationStateStore.clearForSignOut() }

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

                // 5. Clear stored session credentials and per-user locale override
                prefsStore.clearSession()
                SoulbeetMediaRepository.shared.clearEndlessSettings()

                // 6. Reset app locale to Auto/System before updating signed-out widget
                LocaleManager.applyAppLocale(
                    context = appContext,
                    tag = null,
                    ioDispatcher = ioDispatcher,
                )

                // 7. Clear Home Screen widget only after session is unconfigured and cleared
                SoulbeetWidgetUpdater.clearToSignedOut(appContext)
            }

            transferSyncJob?.cancel()
            transferSyncJob = null
            pendingImportedTitles.clear()
            connectController.cancelDialJobs(clearConnectState = true)
            hiddenTriageIds.value = emptySet()
            queueTracksById = emptyMap()
            decisions.endAll()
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
                        localePreference = null,
                        endlessEnabled = true,
                        endlessFeel = org.soulbeet.media.ENDLESS_FEEL_BALANCED,
                        endlessBatchSize = DEFAULT_ENDLESS_BATCH_SIZE,
                        endlessTriggerRemaining = DEFAULT_ENDLESS_TRIGGER_REMAINING,
                        endlessIncludeDiscovery = false,
                    ),
                    liveWeatherLocationEnabled = it.config.liveWeatherLocationEnabled,
                    shareNotificationsEnabled = it.shareNotificationsEnabled,
                    shareNotificationPreferenceLoaded = it.shareNotificationPreferenceLoaded,
                )
            }
            unsent?.let(::showNotice)
        }
    }

    // =========================================================================
    // Navigation & Global Controls
    // =========================================================================

    fun selectTab(tab: AppTab) {
        if (tab == AppTab.HOME) refreshResume()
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

    fun toggleOfflineOnly(): Job {
        musicChosen()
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
            albumDownloadJobs.values.forEach { it.cancel() }
            albumDownloadJobs.clear()
            acquireRequestJobs.values.forEach { it.cancel() }
            acquireRequestJobs.clear()
            localAcquireRequestIds.clear()
            pendingAutoDownloadEvents.clear()
            sourcePicks.clear()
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
            notificationsFetchJob?.cancel()
            notificationsFetchJob = null
            sharedBatchPollJob?.cancel()
            sharedBatchPollJob = null
            foregroundBannerJob?.cancel()
            foregroundBannerJob = null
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
                stoppingTransfers = if (next) emptySet() else state.stoppingTransfers,
                transferRefusals = if (next) emptyMap() else state.transferRefusals,
                discardReview = if (next) null else state.discardReview,
                isSearchingRemote = if (next) false else state.isSearchingRemote,
                remoteSearchError = if (next) null else state.remoteSearchError,
                remoteAlbumDetail = if (next) null else state.remoteAlbumDetail,
                remoteArtistDetail = if (next) null else state.remoteArtistDetail,
                trackAcquireStates = if (next) emptyMap() else state.trackAcquireStates,
                albumDownloadStates = if (next) emptyMap() else state.albumDownloadStates,
                foregroundShareBanner = if (next) null else state.foregroundShareBanner,
                sharedBatch = if (next) state.sharedBatch.copy(indexingPollActive = false) else state.sharedBatch,
            )
        }
        return viewModelScope.launch {
            previousJob?.join()
            ensureActive()
            setOfflineOnlyPrefAction(next)
            val core = coreClientProvider()
            core?.setOfflineOnly(next)
            oneStarController.load()
            SoulbeetMediaRepository.shared.setOfflineOnly(next)

            if (next) {
                runCatching { cancelShareNotificationWorkAction() }
                // The core ends the connection of the transfers itself and keeps what it cannot ask for again.
                withContext(ioDispatcher) { runCatching { core?.disconnectWs() } }
            } else {
                val notificationsEnabled = withContext(ioDispatcher) {
                    runCatching { shareNotificationStateStore.isNotificationsEnabled() }.getOrDefault(false)
                }
                if (notificationsEnabled && _uiState.value.config.isConfigured) {
                    runCatching { scheduleShareNotificationWorkAction() }
                } else {
                    runCatching { cancelShareNotificationWorkAction() }
                }
                if (core != null) {
                    refreshEndlessSettingsFromCore(core, replay = true)
                    connectWsIfOnline(core)
                    DiscoveryPlayWorker.recover(appContext, core)
                    runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext) }
                    runCatching { startKeptDownloadsAction() }
                    scheduleCoreDomainSync(delayMs = 500L)
                    refreshNotifications(forceList = _uiState.value.notificationsInbox.isOpen)
                    shareController.onReturnOnline()
                }
            }

            if (!next) refreshResume()
            if (next) discoveryMixEditor.invalidate()
            if (_uiState.value.showSettingsSheet) refreshDiscoveryHistory()
            val shouldReloadTracks = _uiState.value.libraryCategory == LibraryCategory.TRACKS ||
                _uiState.value.libraryTracks.isNotEmpty()
            refreshLibrarySnapshot(refreshTracks = !shouldReloadTracks)
            if (shouldReloadTracks) {
                libraryTracks.reload()
            }
            val activeQuery = _uiState.value.searchQuery.trim()
            if (activeQuery.isNotEmpty()) {
                launchSplitSearch(query = activeQuery, localDelayMs = 0L, remoteDelayMs = 0L, isOfflineOnly = next)
            }
            if (!next || !warnIfDownloadFolderUnavailable()) {
                showNotice(if (next) "Offline Only mode active" else "Back online")
            }
        }.also { offlineToggleJob = it }
    }

    fun toggleOledMode(enabled: Boolean) {
        viewModelScope.launch { prefsStore.setOledMode(enabled) }
    }

    fun setLocalePreference(tag: String?) {
        val cleanTag = tag?.trim()?.takeIf { it.isNotEmpty() }
        val core = coreClientProvider()
        val gen = localeChangeGen.incrementAndGet()
        fun current() = localeChangeGen.get() == gen && coreClientProvider() === core
        _uiState.update { it.copy(config = it.config.copy(localePreference = cleanTag)) }
        localePreferenceJob = viewModelScope.launch {
            if (!current()) return@launch
            prefsStore.setLocalePreference(cleanTag)
            if (!current()) return@launch
            if (core != null) launch(ioDispatcher) {
                if (current()) {
                    try {
                        core.setLocalePreference(cleanTag)
                    } catch (cancelled: CancellationException) {
                        throw cancelled
                    } catch (error: Exception) {
                        android.util.Log.w("SoulbeetLocale", "Could not save language in core", error)
                    }
                }
            }
            LocaleManager.applyAppLocale(
                context = appContext,
                tag = cleanTag,
                ioDispatcher = ioDispatcher,
                onCoreLocaleUpdated = { if (current()) core?.setActiveLocale(it) },
            )
        }
    }

    internal fun syncActiveLocaleToCore(
        core: CoreClient,
        savedTag: String? = _uiState.value.config.localePreference,
    ) {
        val effectiveBcp47 = LocalizedContext.effectiveBcp47(appContext, savedTag)
        core.setActiveLocale(effectiveBcp47)
    }

    internal suspend fun refreshBootstrapFromCore(
        core: CoreClient,
        backfillRole: Boolean = false,
    ): FfiClientBootstrap? {
        val localeGenBefore = localeChangeGen.get()
        val boot = withContext(ioDispatcher) {
            runCatching { core.fetchBootstrap() }.getOrNull()
        } ?: return null
        if (coreClientProvider() !== core) return null
        val linked = withContext(ioDispatcher) { runCatching { core.hasMusicServer() }.getOrNull() }
        if (linked != null) _uiState.update { it.copy(favorites = it.favorites.copy(linked = linked)) }
        if (backfillRole) {
            val resolvedRole = if (boot.isAdmin) "admin" else "user"
            runCatching { prefsStore.setUserRole(resolvedRole) }
            _uiState.update { st ->
                st.copy(config = st.config.copy(role = resolvedRole))
            }
        }
        reconcileLocaleFromCore(core, localeGenBefore)
        return boot
    }

    internal suspend fun reconcileLocaleFromCore(
        core: CoreClient,
        expectedGen: Long = localeChangeGen.get(),
    ) {
        // The Activity restart can start a refresh after the tap but before the core saves it.
        fun current() = localeChangeGen.get() == expectedGen &&
            localePreferenceJob?.isActive != true && coreClientProvider() === core
        if (!current()) return
        val mergedPreference = core.getLocalePreference()?.trim()?.takeIf { it.isNotEmpty() }
        val currentLocal = _uiState.value.config.localePreference?.trim()?.takeIf { it.isNotEmpty() }
        val effectiveBcp47 = LocalizedContext.effectiveBcp47(appContext, mergedPreference)
        if (mergedPreference != currentLocal) {
            _uiState.update { st ->
                st.copy(config = st.config.copy(localePreference = mergedPreference))
            }
            prefsStore.setLocalePreference(mergedPreference)
            if (!current()) return
            LocaleManager.applyAppLocale(
                context = appContext,
                tag = mergedPreference,
                ioDispatcher = ioDispatcher,
                onCoreLocaleUpdated = { if (current()) core.setActiveLocale(it) },
            )
        } else if (core.getActiveLocale() != effectiveBcp47) {
            core.setActiveLocale(effectiveBcp47)
        }
    }

    fun setLibrarySecondaryAction(action: LibrarySecondaryAction) {
        viewModelScope.launch {
            prefsStore.setLibrarySecondaryAction(action)
            SoulbeetMediaRepository.shared.setLibrarySecondaryAction(action)
        }
    }

    fun setAudioQualityProfile(profileKey: String) {
        saveDownloadSetting {
            val repository = SoulbeetMediaRepository.shared
            if (repository.playbackState.value.qualityProfileKey == profileKey) return@saveDownloadSetting
            prefsStore.setQualityProfile(profileKey)
            repository.setQualityProfileKey(profileKey)
        }
    }

    fun setAutoPinDriveMix(enabled: Boolean) = updateCachePolicy(
        persist = { prefsStore.setAutoPinDriveMix(enabled) },
        mutate = { it.copy(autoPinDriveMix = enabled) },
    )

    fun setAutoPinStarred(enabled: Boolean) = updateCachePolicy(
        persist = { prefsStore.setAutoPinStarred(enabled) },
        mutate = { it.copy(autoPinStarred = enabled) },
    )

    fun setAutoPinWeeklyRadar(enabled: Boolean) = updateCachePolicy(
        persist = { prefsStore.setAutoPinWeeklyRadar(enabled) },
        mutate = { it.copy(autoPinWeeklyRadar = enabled) },
    )

    fun setAutoPinActiveSeasonal(enabled: Boolean) = updateCachePolicy(
        persist = { prefsStore.setAutoPinActiveSeasonal(enabled) },
        mutate = { it.copy(autoPinActiveSeasonal = enabled) },
    )

    fun setWifiOnlyAutoCache(enabled: Boolean) = updateCachePolicy(
        persist = { prefsStore.setWifiOnlyAutoCache(enabled) },
        mutate = { it.copy(wifiOnlyAutoCache = enabled) },
    )

    private fun saveDownloadSetting(save: suspend () -> Unit) {
        viewModelScope.launch {
            try {
                cachePolicyMutex.withLock {
                    _uiState.update { it.copy(downloadSettingsError = null) }
                    save()
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: FfiException.AudioStorageFull) {
                val message = LocalizedContext.wrapSaved(appContext).getString(R.string.android_settings_limit_too_low)
                _uiState.update { it.copy(downloadSettingsError = message) }
            } catch (_: Exception) {
                showNotice(
                    LocalizedContext.wrapSaved(appContext).getString(R.string.android_settings_download_save_failed),
                    isError = true,
                )
            }
        }
    }

    private fun updateCachePolicy(
        persist: suspend () -> Unit,
        mutate: (FfiCachePolicy) -> FfiCachePolicy,
    ) = saveDownloadSetting {
        val core = checkNotNull(coreClientProvider())
        val previous = core.cachePolicy()
        val next = mutate(previous)
        if (previous == next) return@saveDownloadSetting
        // A reduction can be refused if manual downloads or inaccessible folders cannot fit.
        withContext(NonCancellable) {
            core.setCachePolicy(next)
            try {
                persist()
            } catch (error: Exception) {
                core.setCachePolicy(previous)
                throw error
            }
        }
        if (previous.wifiOnlyAutoCache != next.wifiOnlyAutoCache) {
            SoulbeetWorkScheduler.schedulePeriodicSync(appContext, wifiOnlyAutoCache = next.wifiOnlyAutoCache)
        }
        val removedRule = (previous.autoPinDriveMix && !next.autoPinDriveMix) ||
            (previous.autoPinStarred && !next.autoPinStarred) ||
            (previous.autoPinWeeklyRadar && !next.autoPinWeeklyRadar) ||
            (previous.autoPinActiveSeasonal && !next.autoPinActiveSeasonal)
        if (removedRule || next.maxBytes != previous.maxBytes) {
            refreshLibrarySnapshot(refreshTracks = false)
            if (next.maxBytes > previous.maxBytes) resumePausedDownloads(core)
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

    private fun refreshEndlessSettingsFromCore(
        core: CoreClient,
        replay: Boolean = false,
        useLocal: Boolean? = null,
        edit: ((FfiEndlessSettings) -> FfiEndlessSettings)? = null,
    ) {
        viewModelScope.launch {
            val settings = SoulbeetMediaRepository.shared.syncEndlessSettings(
                core = core,
                isCurrent = { coreClientProvider() === core },
                replay = replay,
                useLocal = useLocal,
                edit = edit,
            )
            if (settings == null) {
                // The player was told of the change at once.
                val saved = SoulbeetMediaRepository.shared.playbackState.value
                if (edit != null && saved.endlessNotSaved) {
                    mediaBridge.setEndlessEnabled(saved.endlessEnabled)
                    mediaBridge.setEndlessFeel(saved.endlessFeel)
                }
                return@launch
            }
            runCatching {
                prefsStore.saveEndlessSettings(
                    isCurrent = { coreClientProvider() === core },
                    enabled = settings.enabled,
                    feel = endlessFeelToKey(settings.feel),
                    batchSize = settings.batchSize.toInt(),
                    triggerRemaining = settings.triggerRemaining.toInt(),
                    includeDiscovery = settings.includeDiscovery,
                )
            }
        }
    }

    private fun editEndless(edit: (FfiEndlessSettings) -> FfiEndlessSettings) {
        val core = coreClientProvider() ?: return
        refreshEndlessSettingsFromCore(core, edit = edit)
    }

    fun retryEndlessSettings() {
        coreClientProvider()?.let { refreshEndlessSettingsFromCore(it, replay = true) }
    }

    fun resolveEndlessSettings(useLocal: Boolean) {
        coreClientProvider()?.let { refreshEndlessSettingsFromCore(it, useLocal = useLocal) }
    }

    fun setEndlessEnabled(enabled: Boolean) {
        if (_uiState.value.isRemoteControlling) {
            if (saysDeviceIsAway()) return
            _uiState.update { it.copy(optimisticRemoteEndless = enabled) }
            sendRemoteCommand(FfiConnectCommand.SetEndless(enabled = enabled))
            return
        }
        setEndlessEnabledInSettings(enabled)
    }

    fun setEndlessEnabledInSettings(enabled: Boolean) {
        if (SoulbeetMediaRepository.shared.playbackState.value.endlessEnabled == enabled) return
        editEndless { it.copy(enabled = enabled) }
        mediaBridge.setEndlessEnabled(enabled)
    }

    fun setEndlessFeel(feelKey: String) {
        val normalized = normalizeEndlessFeelKey(feelKey)
        if (SoulbeetMediaRepository.shared.playbackState.value.endlessFeel == normalized) return
        editEndless { it.copy(feel = parseEndlessFeel(normalized)) }
        mediaBridge.setEndlessFeel(normalized)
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
        editEndless { it.copy(batchSize = clamped.toUInt()) }
    }

    fun setEndlessTriggerRemaining(triggerRemaining: Int) {
        val clamped = triggerRemaining.coerceIn(MIN_ENDLESS_TRIGGER_REMAINING, MAX_ENDLESS_TRIGGER_REMAINING)
        editEndless { it.copy(triggerRemaining = clamped.toUInt()) }
    }

    fun resetEndlessTiming() {
        editEndless {
            it.copy(
                batchSize = DEFAULT_ENDLESS_BATCH_SIZE.toUInt(),
                triggerRemaining = DEFAULT_ENDLESS_TRIGGER_REMAINING.toUInt(),
            )
        }
    }

    fun setEndlessIncludeDiscovery(includeDiscovery: Boolean) {
        editEndless { it.copy(includeDiscovery = includeDiscovery) }
    }

    private suspend fun warnIfDownloadFolderUnavailable(): Boolean {
        val saved = _uiState.value.config.downloadTreeUri ?: return false
        val available = withContext(ioDispatcher) {
            DeviceAudioStorage.canWrite(appContext.contentResolver, Uri.parse(saved))
        }
        if (available || saved != _uiState.value.config.downloadTreeUri) return false
        showNotice("Can’t reach your downloads. Choose the folder again in Settings.", isError = true)
        return true
    }

    fun setDownloadFolder(tree: Uri?) {
        viewModelScope.launch {
            try {
                withContext(ioDispatcher) { prefsStore.setDownloadFolder(tree) }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                showNotice("Choose a folder on this device and allow Soulbeet to save music there.", isError = true)
                return@launch
            }
            showNotice(if (tree == null) "New downloads will stay in Soulbeet" else "Download folder saved")
            // Re-selecting a folder restores access even when the preference itself didn't change.
            refreshLibrarySnapshot()
            coreClientProvider()?.let { resumePausedDownloads(it) }
        }
    }

    private suspend fun resumePausedDownloads(core: CoreClient) {
        try {
            if (ManualPinDownloads.restore(core) && !core.isOfflineOnly()) {
                startKeptDownloadsAction()
            }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            showNotice(
                LocalizedContext.wrapSaved(appContext).getString(R.string.android_settings_download_resume_failed),
                isError = true,
            )
        }
    }

    fun setCacheMaxAudioBytes(maxBytes: Long) {
        if (maxBytes <= 0L) return
        updateCachePolicy(
            persist = { prefsStore.setCacheMaxAudioBytes(maxBytes) },
            mutate = { it.copy(maxBytes = maxBytes.toULong()) },
        )
    }

    fun clearUnpinnedCache() {
        viewModelScope.launch {
            val context = LocalizedContext.wrapSaved(appContext)
            try {
                val core = checkNotNull(coreClientProvider())
                val removed = cachePolicyMutex.withLock {
                    val count = core.clearUnpinnedCache()
                    check(core.cacheStats().unpinnedAudioBytes == 0uL)
                    count
                }
                refreshLibrarySnapshot(refreshTracks = false)
                resumePausedDownloads(core)
                val message = if (removed > 0uL) {
                    R.string.android_settings_temporary_music_cleared
                } else {
                    R.string.android_settings_temporary_music_empty
                }
                showNotice(context.getString(message))
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                showNotice(context.getString(R.string.android_settings_temporary_music_failed), isError = true)
            }
        }
    }

    private fun resetDiscoveryHistory() {
        historyJob?.cancel()
        historyRefreshPending = false
        _discoveryHistory.value = DiscoveryHistoryState()
    }

    fun refreshDiscoveryHistory() = requestDiscoveryHistory(null)

    fun setDiscoveryHistory(enabled: Boolean) = requestDiscoveryHistory(enabled)

    private fun requestDiscoveryHistory(enabled: Boolean?) {
        val current = _discoveryHistory.value
        if (current.saving) {
            if (enabled == null) historyRefreshPending = true
            return
        }
        val cfg = _uiState.value.config
        val core = coreClientProvider()
        if (core == null || !cfg.isConfigured) {
            _discoveryHistory.value = DiscoveryHistoryState(loading = false, failed = true)
            return
        }
        val offline = cfg.offlineOnly || core.isOfflineOnly()
        val expected = current.policy
        if (enabled != null && (offline || current.loading || expected == null || enabled == expected.enabled)) return
        val session = sessionGen.get()
        historyJob?.cancel()
        _discoveryHistory.value = current.copy(loading = enabled == null, saving = enabled != null, failed = false)
        historyJob = viewModelScope.launch {
            val result = withContext(ioDispatcher) {
                try {
                    val policy = when {
                        offline -> core.discoveryHistory()
                        enabled == null -> core.refreshDiscoveryHistory()
                        else -> core.setDiscoveryHistory(requireNotNull(expected), enabled)
                    }
                    DiscoveryHistoryState(policy, loading = false)
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    // A lost save response may have applied. Read the effective value without repeating the write.
                    val confirmed = if (enabled != null) {
                        runCatching { core.refreshDiscoveryHistory() }.getOrNull()
                    } else null
                    val cached = confirmed ?: runCatching { core.discoveryHistory() }.getOrNull()
                    DiscoveryHistoryState(cached, loading = false, failed = true)
                }
            }
            if (sessionGen.get() != session || coreClientProvider() !== core) return@launch
            _discoveryHistory.value = result
            mediaRepository.onDiscoveryHistoryChanged(result.policy)
            if (historyRefreshPending) {
                historyRefreshPending = false
                historyJob = null
                refreshDiscoveryHistory()
            }
        }
    }

    fun setShowSettingsSheet(show: Boolean) {
        if (!show) discoveryMixEditor.invalidate()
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
                settingsAtOneStar = false,
                oneStar = state.oneStar.copy(refused = null),
                downloadSettingsError = null,
                showChangePasswordDialog = if (show) state.showChangePasswordDialog else false,
                passwordChangeError = if (show) state.passwordChangeError else null,
                acceptSharesLoading = if (willLoadAcceptShares) true else state.acceptSharesLoading,
                acceptSharesError = if (willLoadAcceptShares) null else state.acceptSharesError,
            )
        }
        if (show) {
            refreshDiscoveryHistory()
            viewModelScope.launch { refreshOutboxAndCacheStats() }
            if (core != null) {
                refreshEndlessSettingsFromCore(core)
            }
            loadAcceptShares()
            oneStarController.load()
        }
    }

    /** Opens the settings at the switch for one-star deletion. Nothing is changed. */
    fun openOneStarSetting() {
        setShowSettingsSheet(true)
        _uiState.update { it.copy(settingsAtOneStar = true) }
    }

    fun loadOneStarDeletion() = oneStarController.load()

    fun setOneStarDeletion(on: Boolean) = oneStarController.set(on)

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
        transferCleanupController.forgetLooks()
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

    fun findTransferMatches(item: String) = transferImportController.findMatches(item)

    fun closeMatchPicker() = transferImportController.close()

    fun resolveImportChoice(item: String, choice: FfiImportChoice) = transferImportController.import(item, choice)

    fun stopTransfers(items: List<FfiTransferItem>) = transferCleanupController.stop(items)

    fun checkLibrary(items: List<String>) = transferCleanupController.checkLibrary(items)

    fun clearTransferHistory(items: List<String>) = transferCleanupController.clearHistory(items)

    fun dismissTransfers(items: List<String>) = transferCleanupController.dismiss(items)

    fun reviewDiscard(item: String, title: String) = transferCleanupController.openReview(item, title)

    fun checkDiscardAgain() = transferCleanupController.checkAgain()

    fun confirmDiscard() = transferCleanupController.confirm()

    fun closeDiscardReview() = transferCleanupController.closeReview()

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

    fun openLinkDevice() {
        val config = _uiState.value.config
        linkDeviceController.open(
            server = AccountPairingServer(apiClient, config),
            username = config.username.ifBlank { savedLanguageString(R.string.android_settings_connected_account) },
            address = config.serverUrl,
            isOpenHttp = isCleartextNonPrivateUrl(config.serverUrl),
        )
    }

    fun closeLinkDevice() = linkDeviceController.close()

    fun linkDeviceAgain() = linkDeviceController.again()

    fun checkLinkCodeAgain() = linkDeviceController.checkAgain()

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

    fun setShareNotificationsEnabled(enabled: Boolean): Job {
        _uiState.update {
            it.copy(
                shareNotificationsEnabled = enabled,
                foregroundShareBanner = if (!enabled) null else it.foregroundShareBanner,
            )
        }
        if (!enabled) {
            foregroundBannerJob?.cancel()
            foregroundBannerJob = null
        }
        return viewModelScope.launch(ioDispatcher) {
            runCatching { shareNotificationStateStore.setNotificationsEnabled(enabled) }
            if (!enabled) {
                runCatching { cancelShareNotificationWorkAction() }
                runCatching { ShareNotificationManager.cancelAllShareNotifications(appContext) }
            } else {
                val cfg = _uiState.value.config
                if (cfg.isConfigured && !cfg.offlineOnly) {
                    runCatching { scheduleShareNotificationWorkAction() }
                }
            }
        }
    }

    // =========================================================================
    // Notifications Inbox & Non-Hijacking Shared Batch Preview
    // =========================================================================

    fun openNotificationsInbox() {
        _uiState.update {
            it.copy(
                notificationsInbox = it.notificationsInbox.copy(
                    isOpen = true,
                    isLoading = true,
                    error = null,
                ),
            )
        }
        refreshNotifications(forceList = true)
    }

    fun closeNotificationsInbox() {
        _uiState.update {
            it.copy(notificationsInbox = it.notificationsInbox.copy(isOpen = false))
        }
    }

    fun refreshNotifications(forceList: Boolean = true) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured) return
        if (cfg.offlineOnly) {
            if (forceList) {
                _uiState.update {
                    it.copy(
                        notificationsInbox = it.notificationsInbox.copy(
                            isLoading = false,
                            error = if (it.notificationsInbox.items.isEmpty()) {
                                "Connect to your server to view notifications."
                            } else {
                                null
                            },
                        ),
                    )
                }
            }
            return
        }
        val gen = notificationsFetchGen.incrementAndGet()
        val mySessionGen = sessionGen.get()
        notificationsFetchJob?.cancel()
        if (forceList) {
            _uiState.update {
                it.copy(
                    notificationsInbox = it.notificationsInbox.copy(
                        isLoading = true,
                        error = null,
                    ),
                )
            }
        }
        notificationsFetchJob = viewModelScope.launch {
            val core = coreClientProvider()
            if (core == null || core.isOfflineOnly()) {
                if (notificationsFetchGen.get() == gen && forceList) {
                    _uiState.update {
                        it.copy(
                            notificationsInbox = it.notificationsInbox.copy(
                                isLoading = false,
                                error = "Connect to your server to view notifications.",
                            ),
                        )
                    }
                }
                return@launch
            }
            val shouldFetchFull = forceList || _uiState.value.notificationsInbox.isOpen
            val result = withContext(ioDispatcher) {
                runCatching {
                    if (shouldFetchFull) {
                        core.listNotifications(limit = 50u, offset = 0u, unreadOnly = false)
                    } else {
                        core.listNotifications(limit = 20u, offset = 0u, unreadOnly = true)
                    }
                }
            }
            if (notificationsFetchGen.get() != gen || sessionGen.get() != mySessionGen) return@launch
            result.onSuccess { page ->
                val unreadIds = page.items
                    .filter { it.readAt == null }
                    .map { it.id.trim() }
                    .filter { it.isNotEmpty() }
                    .toSet()
                val cachedPayloads = page.items.mapNotNull { it.toCachedSharePayload() }
                val baselineEntries = LinkedHashMap<String, String>()
                for (item in page.items) {
                    val batchId = item.sharePayload?.batchId?.trim().orEmpty()
                    if (item.id.isNotBlank() && batchId.isNotEmpty()) {
                        baselineEntries[item.id.trim()] = batchId
                    }
                }
                val maxCreatedAt = page.items
                    .mapNotNull { parseNotificationEpochSec(it.createdAt) }
                    .maxOrNull()
                    ?: 0L
                withContext(ioDispatcher) {
                    if (cachedPayloads.isNotEmpty()) {
                        runCatching { shareNotificationStateStore.cachePayloads(cachedPayloads) }
                    }
                    val snap = runCatching { shareNotificationStateStore.getSnapshot() }.getOrNull()
                    if (snap != null && !snap.baselineInitialized) {
                        runCatching {
                            shareNotificationStateStore.markBaselineInitialized(
                                entries = baselineEntries,
                                lastCreatedAtEpochSec = maxCreatedAt,
                            )
                        }
                    }
                    if (ShareNotificationManager.shouldReconcileUnreadPage(
                            unreadCount = page.unreadCount,
                            fetchedUnreadCount = unreadIds.size,
                            unreadOnly = !shouldFetchFull,
                            nextCursor = page.nextCursor,
                        )
                    ) {
                        runCatching {
                            ShareNotificationManager.reconcileActiveNotifications(appContext, unreadIds)
                        }
                    }
                }
                if (notificationsFetchGen.get() != gen || sessionGen.get() != mySessionGen) return@launch
                _uiState.update { state ->
                    state.copy(
                        unreadNotificationCount = page.unreadCount.toInt().coerceAtLeast(0),
                        notificationsInbox = if (shouldFetchFull) {
                            state.notificationsInbox.copy(
                                isLoading = false,
                                items = page.items,
                                error = null,
                            )
                        } else {
                            state.notificationsInbox
                        },
                    )
                }
            }.onFailure { err ->
                if (forceList) {
                    _uiState.update { state ->
                        state.copy(
                            notificationsInbox = state.notificationsInbox.copy(
                                isLoading = false,
                                error = formatShareError(err),
                            ),
                        )
                    }
                }
            }
        }
    }

    fun markNotificationRead(notificationId: String) {
        val cleanId = notificationId.trim()
        if (cleanId.isEmpty()) return
        val wasUnread = _uiState.value.notificationsInbox.items
            .firstOrNull { it.id == cleanId }
            ?.let { it.readAt == null }
        val nowIso = java.time.Instant.now().toString()
        _uiState.update { state ->
            val updatedItems = state.notificationsInbox.items.map { item ->
                if (item.id == cleanId && item.readAt == null) item.copy(readAt = nowIso) else item
            }
            val nextUnread = when {
                wasUnread == true -> (state.unreadNotificationCount - 1).coerceAtLeast(0)
                wasUnread == false -> state.unreadNotificationCount
                else -> (state.unreadNotificationCount - 1).coerceAtLeast(0)
            }
            state.copy(
                unreadNotificationCount = nextUnread,
                notificationsInbox = state.notificationsInbox.copy(items = updatedItems),
            )
        }
        val mySessionGen = sessionGen.get()
        viewModelScope.launch(ioDispatcher) {
            val core = coreClientProvider() ?: return@launch
            if (core.isOfflineOnly()) return@launch
            runCatching { core.markNotificationsRead(listOf(cleanId), all = false) }
            if (sessionGen.get() != mySessionGen) return@launch
            runCatching {
                ShareNotificationManager.cancelForNotificationId(appContext, cleanId)
            }
        }
    }

    fun markAllNotificationsRead() {
        val nowIso = java.time.Instant.now().toString()
        _uiState.update { state ->
            state.copy(
                unreadNotificationCount = 0,
                notificationsInbox = state.notificationsInbox.copy(
                    items = state.notificationsInbox.items.map { item ->
                        if (item.readAt == null) item.copy(readAt = nowIso) else item
                    },
                ),
            )
        }
        viewModelScope.launch(ioDispatcher) {
            runCatching { ShareNotificationManager.cancelAllShareNotifications(appContext) }
            val core = coreClientProvider() ?: return@launch
            if (core.isOfflineOnly()) return@launch
            runCatching { core.markNotificationsRead(emptyList(), all = true) }
        }
    }

    fun dismissNotification(notificationId: String) {
        val cleanId = notificationId.trim()
        if (cleanId.isEmpty()) return
        val existing = _uiState.value.notificationsInbox.items.firstOrNull { it.id == cleanId }
        val wasUnread = existing?.readAt == null
        _uiState.update { state ->
            state.copy(
                unreadNotificationCount = if (wasUnread) {
                    (state.unreadNotificationCount - 1).coerceAtLeast(0)
                } else {
                    state.unreadNotificationCount
                },
                notificationsInbox = state.notificationsInbox.copy(
                    items = state.notificationsInbox.items.filterNot { it.id == cleanId },
                ),
            )
        }
        viewModelScope.launch(ioDispatcher) {
            existing?.sharePayload?.batchId?.takeIf { it.isNotBlank() }?.let { batchId ->
                runCatching { ShareNotificationManager.cancelForBatch(appContext, batchId) }
            }
            val core = coreClientProvider() ?: return@launch
            if (core.isOfflineOnly()) return@launch
            runCatching { core.dismissNotifications(listOf(cleanId), all = false) }
        }
    }

    fun openNotification(notification: FfiUserNotification) {
        val batchId = notification.sharePayload?.batchId?.trim().orEmpty()
        if (batchId.isEmpty()) {
            if (notification.readAt == null) {
                markNotificationRead(notification.id)
            }
            return
        }
        openSharedBatch(
            batchId = batchId,
            notificationId = notification.id,
            recipientUserId = null,
        )
    }

    fun openSharedBatchFromHistory(entry: FfiShareHistoryEntry) {
        val originLower = entry.origin.trim().lowercase(java.util.Locale.ROOT)
        if (originLower == "migration" || originLower == "migrated") return
        val batchId = entry.batchId.trim()
        if (batchId.isEmpty()) return
        val currentUser = _uiState.value.config.username.trim()
        val isOutgoing = currentUser.isNotEmpty() &&
            entry.senderUsername.equals(currentUser, ignoreCase = true) &&
            !entry.recipientUsername.equals(currentUser, ignoreCase = true)
        openSharedBatch(
            batchId = batchId,
            notificationId = null,
            recipientUserId = if (isOutgoing) entry.recipientUserId.takeIf { it.isNotBlank() } else null,
        )
    }

    fun dismissForegroundShareBanner() {
        foregroundBannerJob?.cancel()
        foregroundBannerJob = null
        _uiState.update { it.copy(foregroundShareBanner = null) }
    }

    fun onClickForegroundShareBanner() {
        val banner = _uiState.value.foregroundShareBanner ?: return
        dismissForegroundShareBanner()
        if (banner.coalescedCount > 1) {
            openNotificationsInbox()
        } else {
            openSharedBatch(batchId = banner.batchId, notificationId = banner.notificationId)
        }
    }

    internal fun onForegroundNotificationReceived(notification: FfiUserNotification, rev: ULong) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        val baseRevs = appliedRevisions ?: FfiDomainRevisions(
            library = 0uL,
            playlists = 0uL,
            curation = 0uL,
            mixes = 0uL,
            discovery = 0uL,
            settings = 0uL,
            notifications = 0uL,
        )
        if (rev > baseRevs.notifications) {
            appliedRevisions = baseRevs.copy(notifications = rev)
        }
        var isNewItem = false
        _uiState.update { state ->
            val alreadyPresent = state.notificationsInbox.items.any { it.id == notification.id }
            isNewItem = !alreadyPresent
            val updatedItems = if (alreadyPresent) {
                state.notificationsInbox.items.map { if (it.id == notification.id) notification else it }
            } else {
                listOf(notification) + state.notificationsInbox.items
            }
            val nextUnread = if (!alreadyPresent && notification.readAt == null) {
                state.unreadNotificationCount + 1
            } else {
                state.unreadNotificationCount
            }
            state.copy(
                unreadNotificationCount = nextUnread,
                notificationsInbox = state.notificationsInbox.copy(items = updatedItems),
            )
        }
        if (!_uiState.value.shareNotificationPreferenceLoaded || !_uiState.value.shareNotificationsEnabled) return
        val batchId = notification.sharePayload?.batchId?.trim().orEmpty()
        if (batchId.isEmpty()) return
        if (!isNewItem && _uiState.value.foregroundShareBanner?.notificationId == notification.id) return

        val existing = _uiState.value.foregroundShareBanner
        val banner = if (existing != null) {
            val nextCount = existing.coalescedCount + 1
            val sender = notification.sharePayload?.senderUsername?.takeIf { it.isNotBlank() } ?: "Household"
            ForegroundShareBannerUi(
                notificationId = notification.id,
                batchId = batchId,
                title = "$nextCount new shared items",
                body = "Latest from $sender · Tap to view",
                coalescedCount = nextCount,
            )
        } else {
            ForegroundShareBannerUi(
                notificationId = notification.id,
                batchId = batchId,
                title = notification.title,
                body = notification.body,
                coalescedCount = 1,
            )
        }
        _uiState.update { it.copy(foregroundShareBanner = banner) }
        foregroundBannerJob?.cancel()
        foregroundBannerJob = viewModelScope.launch {
            delay(FOREGROUND_SHARE_BANNER_DURATION_MS)
            _uiState.update { state ->
                if (state.foregroundShareBanner == banner) {
                    state.copy(foregroundShareBanner = null)
                } else {
                    state
                }
            }
        }
    }

    fun openSharedBatch(
        batchId: String,
        notificationId: String? = null,
        recipientUserId: String? = null,
    ) {
        val cleanBatchId = batchId.trim()
        if (cleanBatchId.isEmpty()) return

        sharedBatchJob?.cancel()
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = null
        sharedBatchActionGen.incrementAndGet()
        sharedBatchPollJob?.cancel()
        sharedBatchPollJob = null
        val gen = sharedBatchGen.incrementAndGet()
        val mySessionGen = sessionGen.get()

        val matchedNotifId = notificationId?.trim()?.takeIf { it.isNotEmpty() }
            ?: _uiState.value.notificationsInbox.items
                .firstOrNull { it.readAt == null && it.sharePayload?.batchId == cleanBatchId }
                ?.id

        _uiState.update { state ->
            state.copy(
                notificationsInbox = state.notificationsInbox.copy(isOpen = false),
                foregroundShareBanner = if (state.foregroundShareBanner?.batchId == cleanBatchId) {
                    null
                } else {
                    state.foregroundShareBanner
                },
                addToPlaylist = null,
                sharedBatch = SharedBatchUiState(
                    isOpen = true,
                    batchId = cleanBatchId,
                    recipientUserId = recipientUserId,
                    isLoading = true,
                ),
            )
        }

        runCatching { ShareNotificationManager.cancelForBatch(appContext, cleanBatchId) }
        if (matchedNotifId != null) {
            markNotificationRead(matchedNotifId)
        }

        val cfg = _uiState.value.config
        val core = coreClientProvider()
        val isOffline = cfg.offlineOnly || core == null || core.isOfflineOnly()

        sharedBatchJob = viewModelScope.launch {
            if (isOffline) {
                val cached = withContext(ioDispatcher) {
                    runCatching { shareNotificationStateStore.getCachedPayload(cleanBatchId) }.getOrNull()
                }
                val offlineTrack = if (cached?.leadSongId != null &&
                    cached.leadSongId in _uiState.value.offlineTrackIds &&
                    core != null
                ) {
                    withContext(ioDispatcher) {
                        runCatching { core.getTracksByIds(listOf(cached.leadSongId)).firstOrNull() }.getOrNull()
                    }
                } else {
                    null
                }
                if (sharedBatchGen.get() != gen || sessionGen.get() != mySessionGen) return@launch
                _uiState.update { state ->
                    state.copy(
                        sharedBatch = state.sharedBatch.copy(
                            isLoading = false,
                            detail = null,
                            offlineFallback = cached,
                            offlineCachedTrack = offlineTrack,
                            error = if (cached == null) {
                                "Connect to your server to view shared music."
                            } else {
                                null
                            },
                            isNotFound = false,
                            indexingPollActive = false,
                        ),
                    )
                }
                return@launch
            }

            val fetchResult = withContext(ioDispatcher) {
                runCatching { core!!.getShareBatch(cleanBatchId, recipientUserId) }
            }
            if (sharedBatchGen.get() != gen || sessionGen.get() != mySessionGen) return@launch

            fetchResult.onSuccess { detail ->
                val shouldPoll = detail.indexingCount > 0u
                _uiState.update { state ->
                    state.copy(
                        sharedBatch = state.sharedBatch.copy(
                            isLoading = false,
                            detail = detail,
                            offlineFallback = null,
                            offlineCachedTrack = null,
                            error = null,
                            isNotFound = false,
                            indexingPollActive = shouldPoll,
                        ),
                    )
                }
                if (shouldPoll) {
                    startSharedBatchIndexingPoll(
                        gen = gen,
                        mySessionGen = mySessionGen,
                        batchId = cleanBatchId,
                        recipientUserId = recipientUserId,
                    )
                }
            }.onFailure { err ->
                val isNotFound = err is FfiException.ServerHttp && err.status.toInt() == 404
                val msg = if (isNotFound) {
                    "This shared item is no longer available"
                } else {
                    formatShareError(err)
                }
                _uiState.update { state ->
                    state.copy(
                        sharedBatch = state.sharedBatch.copy(
                            isLoading = false,
                            detail = null,
                            error = msg,
                            isNotFound = isNotFound,
                            indexingPollActive = false,
                        ),
                    )
                }
            }
        }
    }

    private fun startSharedBatchIndexingPoll(
        gen: Long,
        mySessionGen: Long,
        batchId: String,
        recipientUserId: String?,
    ) {
        sharedBatchPollJob?.cancel()
        sharedBatchPollJob = viewModelScope.launch {
            var attempts = 0
            while (attempts < SHARED_BATCH_POLL_MAX_ATTEMPTS &&
                sharedBatchGen.get() == gen &&
                sessionGen.get() == mySessionGen &&
                _uiState.value.sharedBatch.isOpen &&
                !_uiState.value.config.offlineOnly
            ) {
                delay(SHARED_BATCH_POLL_INTERVAL_MS)
                attempts++
                if (sharedBatchGen.get() != gen ||
                    sessionGen.get() != mySessionGen ||
                    !_uiState.value.sharedBatch.isOpen ||
                    _uiState.value.config.offlineOnly
                ) {
                    break
                }
                val core = coreClientProvider() ?: break
                if (core.isOfflineOnly()) break
                val detail = withContext(ioDispatcher) {
                    runCatching { core.getShareBatch(batchId, recipientUserId) }.getOrNull()
                } ?: continue
                if (sharedBatchGen.get() != gen || sessionGen.get() != mySessionGen) break
                val stillIndexing = detail.indexingCount > 0u
                _uiState.update { state ->
                    if (!state.sharedBatch.isOpen || state.sharedBatch.batchId != batchId) return@update state
                    state.copy(
                        sharedBatch = state.sharedBatch.copy(
                            detail = detail,
                            indexingPollActive = stillIndexing && attempts < SHARED_BATCH_POLL_MAX_ATTEMPTS,
                        ),
                    )
                }
                if (!stillIndexing) break
            }
            if (sharedBatchGen.get() == gen && sessionGen.get() == mySessionGen) {
                _uiState.update { state ->
                    if (!state.sharedBatch.isOpen || state.sharedBatch.batchId != batchId) return@update state
                    state.copy(sharedBatch = state.sharedBatch.copy(indexingPollActive = false))
                }
            }
        }
    }

    fun refreshSharedBatch() {
        val current = _uiState.value.sharedBatch
        if (!current.isOpen || current.batchId.isBlank()) return
        openSharedBatch(
            batchId = current.batchId,
            notificationId = null,
            recipientUserId = current.recipientUserId,
        )
    }

    fun closeSharedBatch() {
        sharedBatchJob?.cancel()
        sharedBatchJob = null
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = null
        sharedBatchActionGen.incrementAndGet()
        sharedBatchPollJob?.cancel()
        sharedBatchPollJob = null
        sharedBatchGen.incrementAndGet()
        _uiState.update { it.copy(sharedBatch = SharedBatchUiState()) }
    }

    internal suspend fun resolveShareTracksForLocalPlayback(
        tracks: List<FfiShareBatchTrack>,
    ): List<FfiTrack> {
        val readyTracks = tracks.filter {
            it.status == FfiShareBatchTrackStatus.READY && !it.songId.isNullOrBlank()
        }
        if (readyTracks.isEmpty()) return emptyList()
        val songIds = readyTracks.mapNotNull { it.songId?.trim()?.takeIf(String::isNotEmpty) }
        val core = coreClientProvider()
        if (core == null) {
            return readyTracks.map(::shareTrackToFallbackFfiTrack)
        }

        val byId = LinkedHashMap<String, FfiTrack>()
        runCatching { core.getTracksByIds(songIds) }
            .getOrDefault(emptyList())
            .forEach { byId[it.id] = it }

        val missing = readyTracks.filter { track ->
            val sid = track.songId?.trim().orEmpty()
            sid.isNotEmpty() && sid !in byId
        }
        if (missing.isNotEmpty() && !core.isOfflineOnly()) {
            val seenAlbumIds = HashSet<String>()
            val syncSongIds = ArrayList<String>()
            for (track in missing) {
                val sid = track.songId?.trim()?.takeIf { it.isNotEmpty() } ?: continue
                val aid = track.albumId?.trim()?.takeIf { it.isNotEmpty() }
                if (aid != null) {
                    if (seenAlbumIds.add(aid)) {
                        syncSongIds.add(sid)
                    }
                } else {
                    syncSongIds.add(sid)
                }
            }
            for (sid in syncSongIds) {
                runCatching { core.syncSongById(sid) }
            }
            val missingIds = missing.mapNotNull { it.songId?.trim()?.takeIf(String::isNotEmpty) }
            runCatching { core.getTracksByIds(missingIds) }
                .getOrDefault(emptyList())
                .forEach { byId[it.id] = it }
        }

        return readyTracks.map { track ->
            val sid = track.songId!!.trim()
            byId[sid] ?: shareTrackToFallbackFfiTrack(track)
        }
    }

    private fun shareTrackToFallbackFfiTrack(track: FfiShareBatchTrack): FfiTrack =
        buildFallbackFfiTrack(
            songId = track.songId!!.trim(),
            title = track.title,
            artist = track.artist,
            album = track.album,
            coverArtId = track.coverArtId,
            durationMs = (track.durationS?.toULong() ?: 0uL) * 1_000uL,
        ).copy(albumId = track.albumId)

    fun playSharedBatch() {
        val sb = _uiState.value.sharedBatch
        val detail = sb.detail
        if (detail == null) {
            val offlineTrack = sb.offlineCachedTrack ?: return
            playQueue(
                tracks = listOf(offlineTrack),
                startIndex = 0,
                sourceLabel = sb.offlineFallback?.senderUsername?.takeIf { it.isNotBlank() }?.let { "Shared by $it" }
                    ?: "Shared Music",
                isAlbumContext = false,
            )
            return
        }
        val ready = detail.tracks.filter {
            it.status == FfiShareBatchTrackStatus.READY && !it.songId.isNullOrBlank()
        }
        if (ready.isEmpty()) {
            showNotice("No ready tracks to play yet")
            return
        }
        val sourceLabel = if (detail.isAlbum && !detail.albumName.isNullOrBlank()) {
            detail.albumName
        } else if (detail.isRecipient) {
            "Shared by ${detail.senderUsername}"
        } else {
            "Shared Music"
        }
        if (_uiState.value.isRemoteControlling) {
            val songIds = ready.mapNotNull { it.songId?.trim()?.takeIf(String::isNotEmpty) }
            sendRemoteLoadQueue(songIds = songIds, startIndex = 0, shuffle = false)
            return
        }
        val mySessionGen = sessionGen.get()
        val myBatchGen = sharedBatchGen.get()
        val myActionGen = sharedBatchActionGen.incrementAndGet()
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = viewModelScope.launch {
            _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = true)) }
            try {
                val hydrated = withContext(ioDispatcher) { resolveShareTracksForLocalPlayback(ready) }
                if (sessionGen.get() != mySessionGen ||
                    sharedBatchGen.get() != myBatchGen ||
                    sharedBatchActionGen.get() != myActionGen
                ) {
                    return@launch
                }
                if (hydrated.isNotEmpty()) {
                    playQueue(
                        tracks = hydrated,
                        startIndex = 0,
                        sourceLabel = sourceLabel,
                        isAlbumContext = detail.isAlbum,
                    )
                }
            } finally {
                if (sessionGen.get() == mySessionGen &&
                    sharedBatchGen.get() == myBatchGen &&
                    sharedBatchActionGen.get() == myActionGen
                ) {
                    _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = false)) }
                }
            }
        }
    }

    fun enqueueSharedBatchNext() {
        val sb = _uiState.value.sharedBatch
        val detail = sb.detail
        if (detail == null) {
            val offlineTrack = sb.offlineCachedTrack ?: return
            enqueueTracksNext(listOf(offlineTrack), sourceLabel = "Up Next")
            return
        }
        val ready = detail.tracks.filter {
            it.status == FfiShareBatchTrackStatus.READY && !it.songId.isNullOrBlank()
        }
        if (ready.isEmpty()) {
            showNotice("No ready tracks to queue yet")
            return
        }
        if (_uiState.value.isRemoteControlling) {
            val songIds = ready.mapNotNull { it.songId?.trim()?.takeIf(String::isNotEmpty) }
            remoteCommandSender(FfiConnectCommand.EnqueueNext(songIds, null))
            return
        }
        val mySessionGen = sessionGen.get()
        val myBatchGen = sharedBatchGen.get()
        val myActionGen = sharedBatchActionGen.incrementAndGet()
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = viewModelScope.launch {
            _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = true)) }
            try {
                val hydrated = withContext(ioDispatcher) { resolveShareTracksForLocalPlayback(ready) }
                if (sessionGen.get() != mySessionGen ||
                    sharedBatchGen.get() != myBatchGen ||
                    sharedBatchActionGen.get() != myActionGen
                ) {
                    return@launch
                }
                if (hydrated.isNotEmpty()) {
                    enqueueTracksNext(hydrated, sourceLabel = "Up Next")
                }
            } finally {
                if (sessionGen.get() == mySessionGen &&
                    sharedBatchGen.get() == myBatchGen &&
                    sharedBatchActionGen.get() == myActionGen
                ) {
                    _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = false)) }
                }
            }
        }
    }

    fun enqueueSharedBatchLast() {
        val sb = _uiState.value.sharedBatch
        val detail = sb.detail
        if (detail == null) {
            val offlineTrack = sb.offlineCachedTrack ?: return
            enqueueTracksLast(listOf(offlineTrack), sourceLabel = "Queue")
            return
        }
        val ready = detail.tracks.filter {
            it.status == FfiShareBatchTrackStatus.READY && !it.songId.isNullOrBlank()
        }
        if (ready.isEmpty()) {
            showNotice("No ready tracks to queue yet")
            return
        }
        if (_uiState.value.isRemoteControlling) {
            val songIds = ready.mapNotNull { it.songId?.trim()?.takeIf(String::isNotEmpty) }
            remoteCommandSender(FfiConnectCommand.EnqueueLast(songIds))
            return
        }
        val mySessionGen = sessionGen.get()
        val myBatchGen = sharedBatchGen.get()
        val myActionGen = sharedBatchActionGen.incrementAndGet()
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = viewModelScope.launch {
            _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = true)) }
            try {
                val hydrated = withContext(ioDispatcher) { resolveShareTracksForLocalPlayback(ready) }
                if (sessionGen.get() != mySessionGen ||
                    sharedBatchGen.get() != myBatchGen ||
                    sharedBatchActionGen.get() != myActionGen
                ) {
                    return@launch
                }
                if (hydrated.isNotEmpty()) {
                    enqueueTracksLast(hydrated, sourceLabel = "Queue")
                }
            } finally {
                if (sessionGen.get() == mySessionGen &&
                    sharedBatchGen.get() == myBatchGen &&
                    sharedBatchActionGen.get() == myActionGen
                ) {
                    _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = false)) }
                }
            }
        }
    }

    fun openSharedTrackPlaylistPicker(track: FfiShareBatchTrack) {
        if (track.status != FfiShareBatchTrackStatus.READY || track.songId.isNullOrBlank()) return
        openAddToPlaylist(shareTrackToFallbackFfiTrack(track))
    }

    fun playSharedBatchTrack(track: FfiShareBatchTrack) {
        val songId = track.songId?.trim()?.takeIf { it.isNotEmpty() } ?: return
        if (track.status != FfiShareBatchTrackStatus.READY) return
        if (_uiState.value.isRemoteControlling) {
            sendRemoteLoadQueue(songIds = listOf(songId), startIndex = 0, shuffle = null)
            return
        }
        val sender = _uiState.value.sharedBatch.detail?.senderUsername
        val sourceLabel = if (!sender.isNullOrBlank()) "Shared by $sender" else "Shared Music"
        val mySessionGen = sessionGen.get()
        val myBatchGen = sharedBatchGen.get()
        val myActionGen = sharedBatchActionGen.incrementAndGet()
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = viewModelScope.launch {
            _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = true)) }
            try {
                val hydrated = withContext(ioDispatcher) {
                    resolveShareTracksForLocalPlayback(listOf(track)).firstOrNull()
                }
                if (sessionGen.get() != mySessionGen ||
                    sharedBatchGen.get() != myBatchGen ||
                    sharedBatchActionGen.get() != myActionGen
                ) {
                    return@launch
                }
                if (hydrated != null) {
                    playTrack(hydrated, sourceLabel = sourceLabel)
                }
            } finally {
                if (sessionGen.get() == mySessionGen &&
                    sharedBatchGen.get() == myBatchGen &&
                    sharedBatchActionGen.get() == myActionGen
                ) {
                    _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = false)) }
                }
            }
        }
    }

    fun enqueueSharedBatchTrackNext(track: FfiShareBatchTrack) {
        val songId = track.songId?.trim()?.takeIf { it.isNotEmpty() } ?: return
        if (track.status != FfiShareBatchTrackStatus.READY) return
        if (_uiState.value.isRemoteControlling) {
            remoteCommandSender(FfiConnectCommand.EnqueueNext(listOf(songId), null))
            return
        }
        val mySessionGen = sessionGen.get()
        val myBatchGen = sharedBatchGen.get()
        val myActionGen = sharedBatchActionGen.incrementAndGet()
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = viewModelScope.launch {
            _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = true)) }
            try {
                val hydrated = withContext(ioDispatcher) {
                    resolveShareTracksForLocalPlayback(listOf(track))
                }
                if (sessionGen.get() != mySessionGen ||
                    sharedBatchGen.get() != myBatchGen ||
                    sharedBatchActionGen.get() != myActionGen
                ) {
                    return@launch
                }
                if (hydrated.isNotEmpty()) {
                    enqueueTracksNext(hydrated, sourceLabel = "Up Next")
                }
            } finally {
                if (sessionGen.get() == mySessionGen &&
                    sharedBatchGen.get() == myBatchGen &&
                    sharedBatchActionGen.get() == myActionGen
                ) {
                    _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = false)) }
                }
            }
        }
    }

    fun enqueueSharedBatchTrackLast(track: FfiShareBatchTrack) {
        val songId = track.songId?.trim()?.takeIf { it.isNotEmpty() } ?: return
        if (track.status != FfiShareBatchTrackStatus.READY) return
        if (_uiState.value.isRemoteControlling) {
            remoteCommandSender(FfiConnectCommand.EnqueueLast(listOf(songId)))
            return
        }
        val mySessionGen = sessionGen.get()
        val myBatchGen = sharedBatchGen.get()
        val myActionGen = sharedBatchActionGen.incrementAndGet()
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = viewModelScope.launch {
            _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = true)) }
            try {
                val hydrated = withContext(ioDispatcher) {
                    resolveShareTracksForLocalPlayback(listOf(track))
                }
                if (sessionGen.get() != mySessionGen ||
                    sharedBatchGen.get() != myBatchGen ||
                    sharedBatchActionGen.get() != myActionGen
                ) {
                    return@launch
                }
                if (hydrated.isNotEmpty()) {
                    enqueueTracksLast(hydrated, sourceLabel = "Queue")
                }
            } finally {
                if (sessionGen.get() == mySessionGen &&
                    sharedBatchGen.get() == myBatchGen &&
                    sharedBatchActionGen.get() == myActionGen
                ) {
                    _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = false)) }
                }
            }
        }
    }

    fun openSharedBatchAlbum() {
        val detail = _uiState.value.sharedBatch.detail ?: return
        val albumId = detail.albumId?.trim()?.takeIf { it.isNotEmpty() }
            ?: detail.tracks.firstNotNullOfOrNull { it.albumId?.trim()?.takeIf(String::isNotEmpty) }
            ?: return
        val firstReadySongId = detail.tracks
            .firstOrNull { it.status == FfiShareBatchTrackStatus.READY && !it.songId.isNullOrBlank() }
            ?.songId
            ?.trim()
        val fallbackTitle = detail.albumName?.takeIf { it.isNotBlank() }
            ?: detail.tracks.firstOrNull()?.album?.takeIf { it.isNotBlank() }
            ?: "Album"
        val fallbackArtist = detail.tracks.firstOrNull()?.artist.orEmpty()
        val fallbackCover = detail.coverArtId ?: detail.tracks.firstNotNullOfOrNull { it.coverArtId }

        val mySessionGen = sessionGen.get()
        val myBatchGen = sharedBatchGen.get()
        val myActionGen = sharedBatchActionGen.incrementAndGet()
        sharedBatchActionJob?.cancel()
        sharedBatchActionJob = viewModelScope.launch {
            _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = true)) }
            val resolvedAlbum = try {
                withContext(ioDispatcher) {
                    val core = coreClientProvider()
                    if (core != null) {
                        val existingTracks = runCatching { core.listTracksByAlbum(albumId) }.getOrDefault(emptyList())
                        if (existingTracks.isEmpty() && firstReadySongId != null && !core.isOfflineOnly()) {
                            runCatching { core.syncSongById(firstReadySongId) }
                        }
                        val fetched = runCatching {
                            core.listAlbums(null).firstOrNull { it.id == albumId }
                        }.getOrNull()
                        if (fetched != null) return@withContext fetched
                    }
                    _uiState.value.albums.firstOrNull { it.id == albumId } ?: FfiAlbum(
                        id = albumId,
                        name = fallbackTitle,
                        artistId = null,
                        artistName = fallbackArtist,
                        year = null,
                        genre = null,
                        songCount = detail.tracks.size.toLong(),
                        durationSecs = detail.tracks.sumOf { it.durationS?.toLong() ?: 0L },
                        coverArtId = fallbackCover,
                        starred = false,
                        createdAt = null,
                        updatedAt = 0L,
                    )
                }
            } finally {
                if (sessionGen.get() == mySessionGen &&
                    sharedBatchGen.get() == myBatchGen &&
                    sharedBatchActionGen.get() == myActionGen
                ) {
                    _uiState.update { it.copy(sharedBatch = it.sharedBatch.copy(isHydratingAction = false)) }
                }
            }
            if (sessionGen.get() != mySessionGen ||
                sharedBatchGen.get() != myBatchGen ||
                sharedBatchActionGen.get() != myActionGen
            ) {
                return@launch
            }
            closeSharedBatch()
            closeShareHistory()
            closeNotificationsInbox()
            setShowSettingsSheet(false)
            openAlbumDetail(resolvedAlbum)
        }
    }

    internal fun consumePendingShareRouteIfReady(cfg: PersistedAppConfig = _uiState.value.config) {
        if (!cfg.isConfigured) return
        val inMemory = pendingShareRoute
        pendingShareRoute = null
        val priorSaveJob = pendingDeepLinkSaveJob
        pendingDeepLinkSaveJob = null
        if (inMemory != null) {
            priorSaveJob?.cancel()
            viewModelScope.launch(ioDispatcher) {
                runCatching { priorSaveJob?.join() }
                runCatching { shareNotificationStateStore.clearPendingDeepLink() }
            }
            when (inMemory) {
                is IncomingRoute.OpenSharedBatch -> openSharedBatch(
                    batchId = inMemory.batchId,
                    notificationId = inMemory.notificationId,
                )
                IncomingRoute.OpenNotificationsInbox -> openNotificationsInbox()
                else -> Unit
            }
            return
        }
        val expectedSessionGen = sessionGen.get()
        viewModelScope.launch {
            val persisted = withContext(ioDispatcher) {
                runCatching { priorSaveJob?.join() }
                runCatching { shareNotificationStateStore.consumePendingDeepLink() }.getOrNull()
            } ?: return@launch
            if (sessionGen.get() != expectedSessionGen || !_uiState.value.config.isConfigured) {
                return@launch
            }
            openSharedBatch(
                batchId = persisted.batchId,
                notificationId = persisted.notificationId,
            )
        }
    }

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
        if (_uiState.value.selectedTab == AppTab.HOME) refreshResume()
        mediaBridge.connect()
        reconnectConnect(force = false)
        val cfg = _uiState.value.config
        if (cfg.offlineOnly && cfg.downloadTreeUri != null && !_uiState.value.showSettingsSheet) {
            viewModelScope.launch { warnIfDownloadFolderUnavailable() }
        }
        if (!cfg.isConfigured || cfg.offlineOnly) return
        oneStarController.load()
        val nowMs = System.currentTimeMillis()
        val elapsedSinceLastForegroundMs = nowMs - lastForegroundedAtMs
        lastForegroundedAtMs = nowMs
        val latestRevs = connectController.lastRevisionsSync.value
        val missedEpochOrRev = latestRevs != null && (
            lastServerEpoch != latestRevs.serverEpoch ||
                appliedRevisions == null ||
                latestRevs.revisions != appliedRevisions
            )
        val latestPendingEpoch = connectController.pendingDomainRefreshEpoch.value
        val missedDomainChange = latestPendingEpoch > lastObservedDomainRefreshEpoch
        if (missedDomainChange) {
            lastObservedDomainRefreshEpoch = latestPendingEpoch
        }
        val latestNotifEpoch = connectController.pendingNotificationsRefreshEpoch.value
        val missedNotifChange = latestNotifEpoch > lastObservedNotificationsRefreshEpoch
        if (missedNotifChange) {
            lastObservedNotificationsRefreshEpoch = latestNotifEpoch
        }
        val stateSnap = _uiState.value
        if (missedNotifChange || elapsedSinceLastForegroundMs > 5_000L) {
            refreshNotifications(forceList = stateSnap.notificationsInbox.isOpen)
        }
        if (latestRevs != null && missedEpochOrRev) {
            onRevisionsSync(latestRevs.serverEpoch, latestRevs.revisions)
        } else if (!stateSnap.isSyncing &&
            (elapsedSinceLastForegroundMs > 5_000L || stateSnap.activeAcquisitionsCount > 0 || missedDomainChange)
        ) {
            scheduleCoreDomainSync(delayMs = 300L)
        }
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
                    val localeGenBefore = localeChangeGen.get()
                    val syncOk = withContext(Dispatchers.IO) {
                        runCatching {
                            SoulbeetWorkScheduler.drainOutbox(appContext, core)
                            SoulbeetWorkScheduler.syncLibrary(appContext, core)
                        }.isSuccess
                    }
                    if (discoverRefreshGen.get() == gen) {
                        if (syncOk) {
                            reconcileLocaleFromCore(core, localeGenBefore)
                        }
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

    /**
     * [aboveTracks] says a failure in the line above the Tracks list, where it was asked for.
     * [isAsked] tells the end, because the listener waits for it.
     */
    fun triggerManualSync(forceFull: Boolean = false, aboveTracks: Boolean = false, isAsked: Boolean = true) {
        if (_uiState.value.isSyncing || manualSyncJob?.isActive == true) return
        val session = sessionGen.get()
        manualSyncJob = viewModelScope.launch {
            _uiState.update { it.copy(isSyncing = true) }
            try {
                val current = coreClientProvider()
                val core = current ?: withContext(ioDispatcher) { SoulbeetCoreProvider.awaitOrNull() }
                if (sessionGen.get() != session) return@launch
                if (core == null) {
                    _uiState.update { it.copy(libraryOpenFailed = true) }
                    return@launch
                }
                if (current == null || _uiState.value.libraryOpenFailed) {
                    attachCoreListener(core)
                    refreshLibrarySnapshot()
                }
                if (core.isOfflineOnly()) {
                    showNotice(LocalizedContext.wrapSaved(appContext).getString(R.string.android_library_refresh_offline))
                    return@launch
                }
                pushWeatherCoordinatesToCore(core, _uiState.value.config)
                val localeGenBefore = localeChangeGen.get()
                libraryTracks.syncStarted()
                withContext(ioDispatcher) {
                    SoulbeetWorkScheduler.drainOutbox(appContext, core)
                    SoulbeetWorkScheduler.syncLibrary(appContext, core, forceFull)
                }
                if (sessionGen.get() != session) return@launch
                libraryTracks.synced()
                reconcileLocaleFromCore(core, localeGenBefore)
                setFavoritesOutdated(false)
                refreshLibrarySnapshot()
                refreshResume()
                refreshRemoteDiscoveryData()
                warmCoverArtInBackground(core)
                if (isAsked) showNotice(LocalizedContext.wrapSaved(appContext).getString(R.string.android_library_refresh_done))
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (err: Exception) {
                if (sessionGen.get() == session) {
                    android.util.Log.w("SoulbeetSync", "Library refresh failed (${err.javaClass.simpleName})")
                    setFavoritesOutdated(true)
                    val said = libraryTracks.syncFailed() && aboveTracks
                    if (!said) {
                        showNotice(
                            LocalizedContext.wrapSaved(appContext).getString(R.string.android_library_refresh_failed),
                            isError = true,
                        )
                    }
                }
            } finally {
                if (sessionGen.get() == session) _uiState.update { it.copy(isSyncing = false) }
            }
        }
    }

    fun drainOutboxNow() {
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val report = withContext(Dispatchers.IO) {
                runCatching {
                    SoulbeetWorkScheduler.drainOutbox(appContext, core)
                }.getOrNull()
            }
            refreshOutboxAndCacheStats()
            if (report != null) {
                showNotice("Replayed ${report.replayed} queued changes (${report.remaining} remaining)")
            }
        }
    }

    fun retryFailedOutbox() {
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val beforeDead = _uiState.value.outboxSummary?.deadLetterCount?.toLong() ?: 0L
            val report = withContext(Dispatchers.IO) {
                runCatching {
                    core.retryDeadLetters()
                    SoulbeetWorkScheduler.drainOutbox(appContext, core)
                }.getOrNull()
            }
            refreshOutboxAndCacheStats()
            if (report != null) {
                val retried = maxOf(beforeDead, report.replayed.toLong())
                showNotice("Retried $retried failed changes (${report.remaining} remaining)")
            } else {
                showNotice("Could not retry failed changes right now", isError = true)
            }
        }
    }

    // --- Sleep Timer Delegations ---

    fun setSleepTimerMinutes(minutes: Int) = mediaBridge.setSleepTimerMinutes(minutes)

    fun setSleepTimerEndOfTrack() = mediaBridge.setSleepTimerEndOfTrack()

    fun extendSleepTimerMinutes(minutes: Int = 5) = mediaBridge.extendSleepTimer(minutes)

    fun cancelSleepTimer() = mediaBridge.cancelSleepTimer()

    // --- TrackRow Queue / Radio / Navigation Ergonomics ---

    fun enqueueTrackNext(track: FfiTrack) {
        enqueueTracksNext(listOf(track), sourceLabel = "Up Next")
    }

    fun enqueueTrackLast(track: FfiTrack) {
        enqueueTracksLast(listOf(track), sourceLabel = "Queue")
    }

    fun enqueueTracksNext(tracks: List<FfiTrack>, sourceLabel: String = "Up Next") {
        if (tracks.isEmpty()) return
        if (_uiState.value.isRemoteControlling) {
            remoteCommandSender(FfiConnectCommand.EnqueueNext(tracks.map { it.id }, null))
        } else {
            enqueueTracksNextLocalAction(tracks, _uiState.value.offlineTrackIds, sourceLabel)
            confirmQueueAction(tracks.size, playNext = true)
        }
    }

    fun enqueueTracksLast(tracks: List<FfiTrack>, sourceLabel: String = "Queue") {
        if (tracks.isEmpty()) return
        if (_uiState.value.isRemoteControlling) {
            remoteCommandSender(FfiConnectCommand.EnqueueLast(tracks.map { it.id }))
        } else {
            enqueueTracksLastLocalAction(tracks, _uiState.value.offlineTrackIds, sourceLabel)
            confirmQueueAction(tracks.size, playNext = false)
        }
    }

    private fun confirmQueueAction(count: Int, playNext: Boolean) {
        val context = LocalizedContext.wrapSaved(appContext)
        val message = if (count == 1) {
            context.getString(if (playNext) R.string.share_playing_next_single else R.string.share_added_queue_single)
        } else {
            val label = if (playNext) R.plurals.share_added_n_up_next else R.plurals.share_added_n_queue
            context.resources.getQuantityString(label, count, count)
        }
        showConfirmation(message)
    }

    fun startTrackRadioForTrack(track: FfiTrack) {
        if (_uiState.value.isRemoteControlling) {
            showNotice("Switch to this phone to start Track Radio")
            return
        }
        playTrack(track, sourceLabel = "${track.title} Radio")
        viewModelScope.launch {
            delay(250L)
            startTrackRadio()
        }
    }

    fun openAlbumForTrack(track: FfiTrack) {
        val albumId = track.albumId?.takeIf { it.isNotBlank() } ?: return
        val existing = _uiState.value.albums.firstOrNull { it.id == albumId }
        if (existing != null) {
            openAlbumDetail(existing)
            return
        }
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val fetched = withContext(Dispatchers.IO) {
                runCatching { core.listAlbums(null).firstOrNull { it.id == albumId } }.getOrNull()
            }
            if (fetched != null) {
                openAlbumDetail(fetched)
            } else {
                openAlbumDetail(
                    FfiAlbum(
                        id = albumId,
                        name = track.albumName.ifBlank { track.title },
                        artistId = track.artistId,
                        artistName = track.artistName,
                        year = track.year,
                        genre = track.genre,
                        songCount = 0L,
                        durationSecs = track.durationSecs ?: 0L,
                        coverArtId = track.coverArtId,
                        starred = false,
                        createdAt = null,
                        updatedAt = 0L,
                    ),
                )
            }
        }
    }

    fun openArtistForTrack(track: FfiTrack) {
        val artistId = track.artistId?.takeIf { it.isNotBlank() } ?: return
        val existing = _uiState.value.artists.firstOrNull { it.id == artistId }
        if (existing != null) {
            openArtistDetail(existing)
            return
        }
        openArtistDetail(
            FfiArtist(
                id = artistId,
                name = track.artistName,
                albumCount = 0L,
                coverArtId = track.coverArtId,
                starred = false,
                musicbrainzId = null,
                updatedAt = 0L,
            ),
        )
    }

    // --- QR Pairing, Native OIDC & OS Share-Sheet Delegations ---

    fun handleIncomingRoute(route: IncomingRoute) {
        when (route) {
            is IncomingRoute.SharedText -> {
                viewModelScope.launch {
                    val cfg = if (_uiState.value.isBooting) prefsStore.getSnapshot() else _uiState.value.config
                    shareCaptureController.handleIncomingSharedText(route.rawText, cfg)
                }
            }

            is IncomingRoute.DevicePairingUri -> {
                viewModelScope.launch {
                    // A phone that is just being disconnected is signed out in a moment.
                    disconnectSessionJob?.join()
                    val cfg = if (_uiState.value.isBooting) prefsStore.getSnapshot() else _uiState.value.config
                    if (cfg.isConfigured) {
                        val name = cfg.username.ifBlank { savedLanguageString(R.string.android_settings_connected_account) }
                        // Until then only the logo is drawn.
                        _uiState.first { !it.isBooting }
                        showNotice(savedLanguageString(R.string.android_qr_already_signed_in, name), isError = true)
                    } else if (!pairingState.value.isRedeeming) {
                        devicePairingController.openSheet()
                        onQrScanned(route.rawUri)
                    }
                }
            }

            is IncomingRoute.OidcCallback -> {
                viewModelScope.launch {
                    val saved = prefsStore.getSnapshot()
                    if (saved.isConfigured || isSigningIn()) return@launch
                    val result = nativeOidcController.handleCallback(
                        code = route.code,
                        error = route.error,
                        returnedState = route.state,
                        deviceName = saved.deviceName,
                    )
                    result.fold(
                        onSuccess = { (serverUrl, exchange) ->
                            finishNativeAuthExchange(SignInPlace.BROWSER, serverUrl, exchange)
                        },
                        onFailure = ::browserSignInFailed,
                    )
                }
            }

            IncomingRoute.OpenNowPlaying -> {
                viewModelScope.launch {
                    val cfg = if (_uiState.value.isBooting) prefsStore.getSnapshot() else _uiState.value.config
                    if (cfg.isConfigured) {
                        setShowNowPlayingSheet(true)
                    }
                }
            }

            is IncomingRoute.OpenSharedBatch -> {
                val stateSnap = _uiState.value
                if (stateSnap.isBooting || !stateSnap.config.isConfigured) {
                    pendingShareRoute = route
                    pendingDeepLinkSaveJob?.cancel()
                    pendingDeepLinkSaveJob = viewModelScope.launch(ioDispatcher) {
                        runCatching {
                            shareNotificationStateStore.savePendingDeepLink(
                                batchId = route.batchId,
                                notificationId = route.notificationId,
                            )
                        }
                    }
                } else {
                    openSharedBatch(
                        batchId = route.batchId,
                        notificationId = route.notificationId,
                    )
                }
            }

            IncomingRoute.OpenNotificationsInbox -> {
                val stateSnap = _uiState.value
                if (stateSnap.isBooting || !stateSnap.config.isConfigured) {
                    pendingShareRoute = route
                } else {
                    openNotificationsInbox()
                }
            }
        }
    }

    fun onActivityResumed() {
        nativeOidcController.onResumedWithoutCallback()
    }

    fun openQrScanner() = devicePairingController.openSheet()

    fun dismissQrScanner() = devicePairingController.closeSheet()

    fun onQrScanned(rawPayload: String) = pair { handleScannedQrPayload(rawPayload, deviceName = it) }

    fun confirmCleartextQrRedemption() = pair { confirmCleartextRedemption(it) }

    fun dismissCleartextQrRedemption() = devicePairingController.dismissCleartextConfirm()

    fun redeemManualPairingCode(serverUrl: String, manualCode: String) =
        pair { redeemManualCode(serverUrl, manualCode, deviceName = it) }

    /** Signs in with the code [send] sends for the device's name, unless another sign-in is running. */
    private fun pair(send: suspend DevicePairingController.(String) -> Result<Pair<String, NativeAuthExchangeResult>>?) {
        viewModelScope.launch {
            val saved = prefsStore.getSnapshot()
            // The sheet already tells about a code on its way.
            if (saved.isConfigured || pairingState.value.isRedeeming) return@launch
            if (isSigningIn()) {
                devicePairingController.refuseWhileBusy()
                return@launch
            }
            devicePairingController.send(saved.deviceName)?.onSuccess { (serverUrl, exchange) ->
                finishNativeAuthExchange(SignInPlace.PAIRING, serverUrl, exchange)
            }
        }
    }

    fun probeServerSsoOptions(serverUrl: String) {
        viewModelScope.launch {
            nativeOidcController.probeServerOptions(serverUrl)
        }
    }

    fun retrySignInOptions(serverUrl: String) {
        viewModelScope.launch {
            nativeOidcController.probeServerOptions(serverUrl, retry = true)
        }
    }

    /** [onLaunchUrl] opens a browser and says whether one came. */
    fun startNativeSsoSignIn(serverUrl: String, onLaunchUrl: (String) -> Boolean) {
        if (_uiState.value.connecting != null) return
        _uiState.update { it.copy(failedSignIn = null) }
        viewModelScope.launch {
            nativeOidcController.startSignIn(serverUrl, onLaunchUrl).onFailure(::browserSignInFailed)
        }
    }

    /** Whether a password, a key, the browser or a code is signing in now. */
    private fun isSigningIn() =
        _uiState.value.connecting != null || oidcState.value.isExchanging || pairingState.value.isRedeeming

    private fun browserSignInFailed(error: Throwable) {
        // What another sign-in says stands.
        if (isSigningIn() || _uiState.value.config.isConfigured) return
        signInFailed(SignInPlace.BROWSER, SignInFailure.of(error))
    }

    private suspend fun finishNativeAuthExchange(
        place: SignInPlace,
        serverUrl: String,
        exchange: NativeAuthExchangeResult,
    ) {
        // The listener is signing in or did so another way since.
        if (_uiState.value.connecting != null || _uiState.value.config.isConfigured) {
            if (place == SignInPlace.PAIRING && pairingState.value.isRedeeming) devicePairingController.refuseWhileBusy()
            return
        }
        beginSignIn(place)
        completeSessionSetup(
            place = place,
            serverUrl = serverUrl,
            authKind = exchange.authKind,
            authToken = exchange.authToken,
            username = exchange.username,
            role = exchange.role,
            preloadedNavidrome = exchange.navidrome,
        )
    }

    fun dismissShareCapture() = shareCaptureController.dismiss()

    fun retryShareCapture() {
        viewModelScope.launch {
            shareCaptureController.retryResolve(_uiState.value.config)
        }
    }

    fun searchFromShareCapture(query: String) {
        shareCaptureController.dismiss()
        selectTab(AppTab.SEARCH)
        if (query.isNotBlank()) {
            onSearchQueryChanged(query)
            submitSearch(query)
        }
    }

    fun playSharedTrackNow(track: ResolvedShareUrlUi.Track) {
        shareCaptureController.dismiss()
        val ownedId = track.alreadyOwnedSongId?.takeIf { it.isNotBlank() }
        if (ownedId != null) {
            viewModelScope.launch {
                playAcquiredSongById(ownedId, track.title)
            }
            return
        }
        viewModelScope.launch {
            val match = track.asMatch()
            if (!opensTransfersFor(match)) {
                acquireAndPlayTrack(match)
                showNotice("Getting \"${track.title}\" ready to play...")
            }
        }
    }

    private fun ResolvedShareUrlUi.Track.asMatch() = FfiOnlineTrackMatch(
        id = sourceUrl.ifBlank { "$artist-$title" },
        mbid = recordingMbid.orEmpty(),
        releaseMbid = null,
        title = title,
        artist = artist,
        artistId = null,
        album = album.orEmpty(),
        albumId = null,
        durationSecs = (durationSecs ?: 0L).toUInt(),
        year = null,
        coverUrl = coverUrl,
        variantLabel = null,
        provider = platform,
    )

    /** Leads to a shared song that is on the list already, so that it is not downloaded once more. */
    private suspend fun opensTransfersFor(match: FfiOnlineTrackMatch): Boolean {
        val listed = askTransfersList(listOf(match))
        val state = _uiState.value.copy(listedSongs = listed).effectiveTrackAcquireState(match)
        val opens = state is TrackAcquireState.NeedsAttention || state == TrackAcquireState.Imported
        if (opens) {
            shareCaptureController.dismiss()
            setShowTransfersSheet(true)
        }
        return opens
    }

    fun addOwnedSharedTrackToQueue(songId: String) {
        shareCaptureController.dismiss()
        viewModelScope.launch {
            val core = SoulbeetCoreProvider.getOrNull() ?: return@launch
            val track = withContext(Dispatchers.IO) {
                runCatching { core.getTrack(songId) }.getOrNull()
                    ?: runCatching { core.syncSongById(songId) }.getOrNull()
            }
            if (track != null) {
                enqueueTrackLast(track)
            } else {
                showNotice("Could not find track in local library", isError = true)
            }
        }
    }

    fun addSharedTrackToLibrary(track: ResolvedShareUrlUi.Track) {
        viewModelScope.launch {
            shareCaptureController
                .addTrackToLibrary(_uiState.value.config, track) { opensTransfersFor(track.asMatch()) }
                ?.onSuccess { message -> showNotice(message) }
        }
    }

    /** What a listener can do in the playlist import of the share sheet. */
    val playlistImport = PlaylistImportActions(
        editLink = shareCaptureController::editLink,
        changeLink = shareCaptureController::changeLink,
        readLink = ::retryShareCapture,
        rename = { name -> shareCaptureController.updateReview { it.rename(name) } },
        toggle = { index -> shareCaptureController.updateReview { it.toggle(index) } },
        toggleAll = { shareCaptureController.updateReview { it.toggleAll() } },
        import = ::importReviewedPlaylist,
        checkAgain = {
            viewModelScope.launch { shareCaptureController.checkReviewAgain(_uiState.value.config) }
        },
        openRefused = { shareCaptureController.updateReview { it.openRefused() } },
        backToResult = { shareCaptureController.updateReview { it.backToResult() } },
        retry = {
            viewModelScope.launch {
                shareCaptureController.retryRefusedSongs(_uiState.value.config)?.let { tellOfRefusedSongs(it) }
            }
        },
        viewActivity = {
            shareCaptureController.dismiss()
            setShowTransfersSheet(true)
        },
        openPlaylist = ::openImportedPlaylist,
        openKept = ::openRefusedSongs,
        dropKept = {
            shareCaptureController.dropKept()
            clearNoticeOfRefusedSongs()
        },
        bringBackKept = shareCaptureController::bringBackKept,
        putAside = shareCaptureController::putAside,
    )

    fun openPlaylistImport() = shareCaptureController.openImport(_uiState.value.config.offlineOnly)

    private fun openRefusedSongs() {
        clearNoticeOfRefusedSongs()
        shareCaptureController.openKept(_uiState.value.config.offlineOnly)
    }

    private var refusedSongsNotice: UiNotice? = null

    /** The songs are on screen or given up, so nothing tells of them once more. */
    private fun clearNoticeOfRefusedSongs() {
        val notice = _uiState.value.notice ?: return
        if (notice == refusedSongsNotice) dismissNotice()
    }

    /** Tells of songs that could not start, once no sheet of an import covers it. */
    private suspend fun tellOfRefusedSongs(kept: KeptImportUi) {
        val state = shareCaptureController.state.first {
            !it.isOpen || it.kept != kept || it.review?.result?.let { shown -> shown.batchId == kept.result.batchId } == true
        }
        if (state.isOpen || state.kept != kept) return
        val resources = LocalizedContext.wrapSaved(appContext).resources
        val action = NoticeAction(kept.openWord(resources), ::openRefusedSongs)
        val notice = UiNotice(kept.line(resources), action = action).also { refusedSongsNotice = it }
        postNotice(notice, ACTION_NOTICE_DURATION_MS)
    }

    private fun openImportedPlaylist() {
        val name = shareCaptureController.state.value.review?.name?.trim() ?: return
        val session = sessionGen.get()
        val playlist = { _uiState.value.playlists.firstOrNull { it.name == name } }
        shareCaptureController.dismiss()
        viewModelScope.launch {
            if (playlist() == null) {
                triggerManualSync(forceFull = false, isAsked = false)
                manualSyncJob?.join()
            }
            if (sessionGen.get() != session) return@launch
            val made = playlist()
            if (made != null) {
                openPlaylistDetail(made)
            } else {
                selectTab(AppTab.LIBRARY)
                setLibraryCategory(LibraryCategory.PLAYLISTS)
            }
        }
    }

    private fun importReviewedPlaylist() {
        val session = sessionGen.get()
        viewModelScope.launch {
            val username = _uiState.value.config.username
            val hasPlaylist = { name: String ->
                _uiState.value.playlists.any {
                    it.name == name && (it.owner.isNullOrBlank() || it.owner.equals(username, ignoreCase = true))
                }
            }
            val end = shareCaptureController.importSongs(_uiState.value.config, hasPlaylist) ?: return@launch
            if (sessionGen.get() != session) return@launch
            if (end.answer.isSuccess) triggerManualSync(forceFull = false, isAsked = false)
            if (!end.unseen) return@launch
            if (end.kept != null) return@launch tellOfRefusedSongs(end.kept)
            val resources = LocalizedContext.wrapSaved(appContext).resources
            val failed = end.failure != null && end.failure != ImportFailure.ALREADY_THERE
            showNotice(end.notice(resources), isError = failed)
        }
    }

    // =========================================================================
    // Play a Mood, Living Mixes Studio, Track Sound Sheet & Your Sound (Thin Wiring)
    // =========================================================================

    fun selectDiscoverStudioMode(mode: DiscoverStudioMode) {
        vibeStudioController.selectDiscoverMode(mode, _uiState.value.config)
    }

    fun applyMoodPreset(preset: VibePresetUi) {
        vibeStudioController.applyPreset(preset, _uiState.value.config)
    }

    fun quickPlayMoodPreset(preset: VibePresetUi) {
        vibeStudioController.applyPreset(preset, _uiState.value.config)
        playMood(preset)
    }

    fun updateMoodFilter(filter: VibeFilterUi) {
        vibeStudioController.updateFilter(filter, _uiState.value.config)
    }

    fun resetMoodFilter() {
        vibeStudioController.resetFilter(_uiState.value.config)
    }

    fun playMood(preset: VibePresetUi? = null) {
        viewModelScope.launch {
            val pressed = musicChoice()
            val stillWanted = { pressed == musicChoice() }
            when (val start = vibeStudioController.startMood(_uiState.value.config, preset, stillWanted)) {
                is MoodStart.Play -> {
                    val resolved = resolveMixTracksToFfi(start.tracks)
                    if (!stillWanted()) return@launch
                    val title = start.preset?.titleRes()?.let(::savedLanguageString) ?: start.title
                    playQueue(tracks = resolved, startIndex = 0, sourceLabel = title)
                }
                MoodStart.Empty -> showNotice(savedLanguageString(R.string.vibe_mood_no_match))
                MoodStart.Failed -> showNotice(savedLanguageString(R.string.vibe_mood_start_failed), isError = true)
                MoodStart.Ignored -> Unit
            }
        }
    }

    fun playMoodPreviewTrack(track: ContextualMixTrackUi) {
        if (!vibeStudioState.value.moodStage(_uiState.value.config.moodTrouble()).playable) return
        viewModelScope.launch {
            val resolved = resolveMixTracksToFfi(listOf(track)).firstOrNull() ?: return@launch
            playTrack(resolved, sourceLabel = "Play a Mood")
        }
    }

    fun openSaveLivingMixSheet() = vibeStudioController.openSaveMixSheet()

    fun saveAsNewLivingMix() = vibeStudioController.saveAsNewMix()

    fun openEditLivingMixSheet(mix: ContextualMixDefinitionUi) = vibeStudioController.openEditMixSheet(mix)

    fun dismissLivingMixEditor() = vibeStudioController.dismissMixEditor()

    fun setLivingMixFilterTab(tab: LivingMixFilterTab) = vibeStudioController.setMixFilterTab(tab)

    fun saveVibeAsLivingMix(request: SaveVibeMixRequestUi) {
        viewModelScope.launch {
            vibeStudioController.saveVibeAsLivingMix(_uiState.value.config, request).fold(
                onSuccess = { saved ->
                    showNotice(savedLanguageString(R.string.discover_saved_living_mix_toast, saved.displayTitle))
                },
                onFailure = {},
            )
        }
    }

    fun updateExistingLivingMix(
        existing: ContextualMixDefinitionUi,
        title: String,
        subtitle: String?,
        hourWindow: HourWindowUi?,
        daysOfWeek: List<Int>,
        weatherConditions: List<WeatherConditionUi>,
        accent: String?,
    ) {
        viewModelScope.launch {
            val isDraftCopy = existing.slug.isBlank()
            vibeStudioController.updateExistingLivingMix(
                config = _uiState.value.config,
                existing = existing,
                title = title,
                subtitle = subtitle,
                hourWindow = hourWindow,
                daysOfWeek = daysOfWeek,
                weatherConditions = weatherConditions,
                accent = accent,
            ).fold(
                onSuccess = { saved ->
                    val verb = if (isDraftCopy) "Created" else "Updated"
                    showNotice("$verb \"${saved.displayTitle}\"")
                },
                onFailure = {},
            )
        }
    }

    fun duplicateBuiltInMix(mix: ContextualMixDefinitionUi) {
        if (_uiState.value.config.offlineOnly || !_uiState.value.config.isConfigured) {
            showNotice("Connect to your server to customize mixes.", isError = true)
            return
        }
        vibeStudioController.duplicateBuiltInMix(mix)
    }

    fun toggleLivingMixEnabled(mix: ContextualMixDefinitionUi, enabled: Boolean) {
        viewModelScope.launch {
            vibeStudioController.toggleMixEnabled(_uiState.value.config, mix, enabled).fold(
                onSuccess = {
                    showNotice(if (enabled) "Enabled \"${mix.displayTitle}\"" else "Muted \"${mix.displayTitle}\"")
                },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Could not update mix state", isError = true)
                },
            )
        }
    }

    fun deleteLivingMix(mix: ContextualMixDefinitionUi) {
        viewModelScope.launch {
            vibeStudioController.deleteLivingMix(_uiState.value.config, mix).fold(
                onSuccess = {
                    showNotice("Removed \"${mix.displayTitle}\"")
                },
                onFailure = { err ->
                    showNotice(err.localizedMessage ?: "Could not delete mix", isError = true)
                },
            )
        }
    }

    fun playLivingMixDefinition(def: ContextualMixDefinitionUi) {
        val existing = _uiState.value.contextualMixes.firstOrNull {
            normalizeMixSlug(it.slug) == normalizeMixSlug(def.slug)
        }
        val target = existing ?: ContextualMixUi(
            slug = def.slug,
            kind = def.kind,
            i18nKey = def.i18nKey,
            title = def.displayTitle,
            subtitle = def.displayDescription,
            countryCode = def.countries.firstOrNull(),
            localPct = def.defaultLocalRatio?.let { (it * 100f).roundToInt() },
            ownedPct = (def.ownedRatio * 100f).roundToInt().coerceIn(0, 100),
            offlinePriority = def.offlinePriority,
            excludeFromCoreTaste = def.excludeFromCoreTaste,
            steering = CultureSteeringOption.BALANCED,
            activeFrom = null,
            activeUntil = null,
            expiresAt = null,
            navidromePlaylistId = null,
            trackCount = def.targetTracks,
            targetTracks = def.targetTracks,
        )
        playContextualMix(target)
    }

    fun tuneLivingMixInMood(mix: ContextualMixDefinitionUi) {
        vibeStudioController.tuneMixInPlayAMood(mix, _uiState.value.config)
    }

    fun openTrackSoundProfile(track: FfiTrack) {
        vibeStudioController.openTrackSoundProfile(
            seed = TrackSoundSeedUi(
                songId = track.id,
                title = track.title,
                artist = track.artistName,
                album = track.albumName.takeIf { it.isNotBlank() },
                coverArtId = track.coverArtId ?: track.id,
            ),
            config = _uiState.value.config,
        )
    }

    fun openCurrentNowPlayingSoundProfile(signalChainSummary: String?) {
        val pb = _uiState.value.effectivePlayback
        val songId = pb.currentTrackId ?: return
        vibeStudioController.openTrackSoundProfile(
            seed = TrackSoundSeedUi(
                songId = songId,
                title = pb.title.ifBlank { "Current Track" },
                artist = pb.artist.ifBlank { "Unknown Artist" },
                album = pb.album.takeIf { it.isNotBlank() },
                coverArtId = pb.coverArtId ?: songId,
                signalChainSummary = signalChainSummary,
            ),
            config = _uiState.value.config,
        )
    }

    fun dismissTrackSoundSheet() = vibeStudioController.dismissTrackSoundSheet()

    fun driftFromTrackSound(seed: TrackSoundSeedUi, similarTracks: List<SimilarLibraryTrackUi>) {
        viewModelScope.launch {
            val allIds = listOf(seed.songId) + similarTracks.map { it.songId }
            val localById = resolveLocalTracksById(allIds)
            val seedFfi = localById[seed.songId] ?: buildStubFfiTrack(
                id = seed.songId,
                title = seed.title,
                artist = seed.artist,
                album = seed.album,
                coverArtId = seed.coverArtId,
            )
            if (similarTracks.isEmpty()) {
                startTrackRadioForTrack(seedFfi)
                return@launch
            }
            val queue = buildList {
                add(seedFfi)
                similarTracks.forEach { sim ->
                    if (sim.songId != seed.songId) {
                        add(localById[sim.songId] ?: similarTrackToFfi(sim))
                    }
                }
            }
            playQueue(tracks = queue, startIndex = 0, sourceLabel = "Drift from ${seed.title}")
        }
    }

    fun playSimilarTrack(sim: SimilarLibraryTrackUi) {
        viewModelScope.launch {
            val local = resolveLocalTracksById(listOf(sim.songId))[sim.songId] ?: similarTrackToFfi(sim)
            playTrack(local, sourceLabel = "Sounds Like This")
        }
    }

    fun playSimilarTrackNext(sim: SimilarLibraryTrackUi) {
        viewModelScope.launch {
            val local = resolveLocalTracksById(listOf(sim.songId))[sim.songId] ?: similarTrackToFfi(sim)
            enqueueTrackNext(local)
        }
    }

    fun driftFromSimilarTrack(sim: SimilarLibraryTrackUi) {
        viewModelScope.launch {
            val local = resolveLocalTracksById(listOf(sim.songId))[sim.songId] ?: similarTrackToFfi(sim)
            startTrackRadioForTrack(local)
        }
    }

    fun jumpFromYourSoundToEra(era: FavoriteEraPortraitUi) {
        vibeStudioController.jumpToEra(era.startYear, era.endYear, _uiState.value.config)
    }

    fun jumpFromYourSoundToStyle(styleLabel: String) {
        vibeStudioController.jumpToStyle(styleLabel, _uiState.value.config)
    }

    fun openRisingArtistFromYourSound(artist: RisingArtistPortraitUi) {
        val matched = _uiState.value.artists.firstOrNull {
            it.name.equals(artist.name, ignoreCase = true)
        }
        if (matched != null) {
            openArtistDetail(matched)
        } else {
            onSearchQueryChanged(artist.name)
            selectTab(AppTab.SEARCH)
            submitSearch(artist.name)
        }
    }

    fun retryMood() = vibeStudioController.retryMood(_uiState.value.config)

    fun retryLivingMixDefinitions() = vibeStudioController.loadMixDefinitions(_uiState.value.config, force = true)

    fun retryYourSoundPortrait() = vibeStudioController.loadYourSoundPortrait(_uiState.value.config, force = true)

    private suspend fun resolveLocalTracksById(ids: List<String>): Map<String, FfiTrack> {
        if (ids.isEmpty()) return emptyMap()
        val core = SoulbeetCoreProvider.getOrNull() ?: return emptyMap()
        return withContext(Dispatchers.IO) {
            runCatching { core.getTracksByIds(ids) }
                .getOrDefault(emptyList())
                .associateBy { it.id }
        }
    }

    private suspend fun resolveMixTracksToFfi(mixTracks: List<ContextualMixTrackUi>): List<FfiTrack> {
        val localById = resolveLocalTracksById(mixTracks.map { it.songId })
        return mixTracks.map { mt ->
            localById[mt.songId] ?: buildStubFfiTrack(
                id = mt.songId,
                title = mt.title,
                artist = mt.artist,
                album = mt.album,
                coverArtId = mt.songId,
                durationSecs = mt.durationSecs ?: 0L,
                starred = mt.starred,
                userRating = mt.rating.toLong(),
            )
        }
    }

    private fun similarTrackToFfi(sim: SimilarLibraryTrackUi): FfiTrack = buildStubFfiTrack(
        id = sim.songId,
        title = sim.title,
        artist = sim.artist,
        album = sim.album,
        coverArtId = sim.coverArtId ?: sim.songId,
        durationSecs = sim.durationSecs ?: 0L,
        starred = sim.starred,
        userRating = sim.rating.toLong(),
        suffix = sim.suffix,
        contentType = sim.contentType,
    )

    private fun buildStubFfiTrack(
        id: String,
        title: String,
        artist: String,
        album: String? = null,
        coverArtId: String? = null,
        durationSecs: Long = 0L,
        starred: Boolean = false,
        userRating: Long = 0L,
        suffix: String? = null,
        contentType: String? = null,
    ): FfiTrack = FfiTrack(
        id = id,
        title = title,
        artistId = null,
        artistName = artist,
        albumId = null,
        albumName = album.orEmpty(),
        trackNumber = null,
        discNumber = null,
        durationSecs = durationSecs,
        year = null,
        genre = null,
        bitRate = null,
        suffix = suffix,
        contentType = contentType,
        sizeBytes = null,
        coverArtId = coverArtId ?: id.takeIf { it.isNotBlank() },
        path = null,
        starred = starred,
        userRating = userRating,
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = false,
        rgTrackGain = null,
        rgAlbumGain = null,
        rgTrackPeak = null,
        rgAlbumPeak = null,
        updatedAt = 0L,
    )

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
        soulbeetApp?.listeningHistory?.expect(pendingOriginDispatch)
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
            showNotice("Download this song first to play it offline.")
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

    fun playSongFromStats(songId: String) {
        viewModelScope.launch {
            val core = coreClientProvider() ?: return@launch
            val song = withContext(ioDispatcher) {
                runCatching { core.getTracksByIds(listOf(songId)).firstOrNull() }.getOrNull()
            } ?: return@launch
            playTrack(song, LocalizedContext.wrapSaved(appContext).getString(R.string.library_tab_stats))
        }
    }

    private fun refreshResume(sync: Boolean = true) {
        val core = coreClientProvider() ?: return
        val session = sessionGen.get()
        viewModelScope.launch(ioDispatcher) {
            if (sync && !_uiState.value.config.offlineOnly) runCatching { core.syncResumePoints() }
            val revision = resumeRevision.incrementAndGet()
            val tiles = runCatching { core.resumeTiles() }.getOrNull() ?: return@launch
            if (sessionGen.get() != session || core !== coreClientProvider()) return@launch
            _uiState.update { state ->
                if (revision != resumeRevision.get()) state
                else state.copy(quickResume = tiles.homeItems(state.config.offlineOnly, state.offlineTrackIds))
            }
        }
    }

    fun resumeItem(item: QuickResumeItem) {
        resumeJob?.cancel()
        val state = _uiState.value
        if (item.isCurrent(state)) {
            if (!state.playback.isPlaying && item.positionMs > 0 && abs(item.positionMs - state.playback.positionMs) > 1000) {
                seekTo(item.positionMs)
            }
            togglePlayPause()
            return
        }
        val core = coreClientProvider() ?: return
        val session = sessionGen.get()
        resumeJob = viewModelScope.launch {
            val id = item.id.substringAfter(':')
            val songs = withContext(ioDispatcher) {
                runCatching {
                    if (item.isPlaylist) core.listTracksByPlaylist(id) else core.listTracksByAlbum(id)
                }.getOrDefault(emptyList())
            }
            val latest = _uiState.value
            if (session != sessionGen.get() || latest.controlledDeviceId != state.controlledDeviceId ||
                latest.playback.queueTrackIds != state.playback.queueTrackIds
            ) return@launch
            val playable = if (latest.config.offlineOnly) songs.filter { it.id in latest.offlineTrackIds } else songs
            if (playable.isEmpty()) {
                val message = if (item.isPlaylist) R.string.android_library_empty_playlist_tracks else R.string.android_library_empty_album_tracks
                showNotice(LocalizedContext.wrapSaved(appContext).getString(message), isError = true)
                refreshResume()
                return@launch
            }
            val (index, position) = item.target(playable.map { it.id })
            val origin = when {
                !item.isPlaylist -> PlaybackOrigin.NonMix
                item.playlistSlug != null -> PlaybackOrigin.Mix(item.playlistSlug, id)
                else -> PlaybackOrigin.Playlist(id)
            }
            playQueue(playable, index, item.title, origin, isAlbumContext = !item.isPlaylist, startPositionMs = position)
        }
    }

    fun playQueue(
        tracks: List<FfiTrack>,
        startIndex: Int = 0,
        sourceLabel: String? = null,
        origin: PlaybackOrigin = PlaybackOrigin.NonMix,
        shuffle: Boolean? = null,
        isAlbumContext: Boolean = false,
        startPositionMs: Long = 0,
        isNewPicks: Boolean = false,
    ) {
        if (tracks.isEmpty()) return
        if (_uiState.value.isRemoteControlling && sendRemoteLoadQueue(
                songIds = tracks.map { it.id },
                startIndex = startIndex.coerceIn(0, tracks.lastIndex),
                shuffle = shuffle,
                startPositionMs = startPositionMs,
            )
        ) {
            return
        }
        val state = _uiState.value
        val offlineIds = state.offlineTrackIds
        val available = offlineIds.takeIf { state.config.offlineOnly }
        val playable = if (available == null) tracks else tracks.filter { it.id in available }
        if (playable.isEmpty()) {
            showNotice("No songs in this list are downloaded yet.")
            return
        }
        val adjustedStart = playableQueueIndex(tracks, startIndex, available)
            ?: if (shuffle == true) playable.indices.random() else 0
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
        mediaBridge.playQueueAtPosition(
            startPositionMs = startPositionMs,
            tracks = playable,
            startIndex = adjustedStart,
            offlineIds = offlineIds,
            sourceLabel = sourceLabel,
            shuffle = shuffle,
            isAlbumContext = isAlbumContext,
            isNewPicks = isNewPicks,
        )
    }

    /**
     * Plays the New picks from [card] on, in front of the queue. If it plays already, that ends:
     * the queue from before comes back, or playback pauses when nothing waits.
     */
    fun playTriageFrom(card: TriageCardItem) {
        val selected = card.track ?: run {
            showNotice(savedLanguageString(R.string.discover_preview_pending))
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
                playQueue(tracks = allDeck, startIndex = startIndex, sourceLabel = AutoBrowseTree.NEW_PICKS_LABEL)
            } else {
                playTrack(selected, sourceLabel = AutoBrowseTree.NEW_PICKS_LABEL)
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
                mediaBridge.leavePicks()
                return
            }
            if (currentState.playback.sourceLabel == AutoBrowseTree.NEW_PICKS_LABEL &&
                (currentState.queueTracks.size > 1 || playableDeck.size <= 1)
            ) {
                mediaBridge.togglePlayPause()
                return
            }
        }
        if (playableDeck.isEmpty()) {
            if (currentState.config.offlineOnly) {
                showNotice("No songs in this list are downloaded yet.")
            } else {
                playPicks(listOf(selected))
            }
            return
        }
        val startIndex = playableDeck.indexOfFirst { it.id == selected.id }
        if (startIndex < 0) playPicks(listOf(selected)) else playPicks(playableDeck, startIndex)
    }

    private fun playPicks(picks: List<FfiTrack>, startIndex: Int = 0) {
        playQueue(picks, startIndex, sourceLabel = AutoBrowseTree.NEW_PICKS_LABEL, isNewPicks = true)
    }

    fun playContainer(
        mediaId: String,
        title: String? = null,
        originOverride: PlaybackOrigin? = null,
    ) {
        val targetId = _controlledDeviceId.value
        if (targetId != null && _uiState.value.isRemoteControlling) {
            if (saysDeviceIsAway()) return
            musicChosen()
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
            val matchedMix = snapshot.contextualMixes.ofPlaylist(plId)
            val matchedPl = snapshot.playlists.firstOrNull { it.id == plId }
            val origin: PlaybackOrigin = if (matchedMix != null) {
                PlaybackOrigin.Mix(slug = normalizeMixSlug(matchedMix.slug), playlistId = plId)
            } else {
                val resolvedSlug = matchedPl?.let { resolvePlaylistSleeveSlug(it.slug, it.kind) }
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
            val localMatch = _uiState.value.playlists.firstOrNull { listOf(mix).ofPlaylist(it.id) != null }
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

        viewModelScope.launch { playFetchedMix(mix, cfg, ::showNotice) }
    }

    // On TV this runs in the player's scope so leaving before the fetch completes cancels playback.
    internal suspend fun playFetchedMix(
        mix: ContextualMixUi,
        cfg: PersistedAppConfig,
        onFailure: (String, Boolean) -> Unit,
    ) {
        val core = SoulbeetCoreProvider.getOrNull() ?: return onFailure("Failed to load ${mix.title}", true)
        apiClient.fetchContextualMixPlaylist(cfg, mix.slug).fold(
            onSuccess = { mixTracks ->
                if (mixTracks.isEmpty()) {
                    onFailure("${mix.title} has no playable tracks yet", false)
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
                onFailure(err.localizedMessage ?: "Failed to load ${mix.title}", true)
            },
        )
    }

    fun togglePlayPause() {
        if (sendRemoteCommand(FfiConnectCommand.TogglePlay)) return
        mediaBridge.togglePlayPause()
    }

    /** Does what helps, while the song that does not play still waits for it. */
    fun recoverPlayback(action: FailureAction) {
        val failed = _uiState.value.playback
        fun waits() = SoulbeetMediaRepository.shared.playbackState.value.run {
            notice is PlaybackNotice.Failed && currentTrackId == failed.currentTrackId && currentIndex == failed.currentIndex
        }
        if (_uiState.value.isRemoteControlling || !waits()) return
        when (action) {
            FailureAction.RETRY -> mediaBridge.play()
            FailureAction.GO_ONLINE -> {
                if (_uiState.value.config.offlineOnly) toggleOfflineOnly()
                viewModelScope.launch {
                    SoulbeetMediaRepository.shared.playbackState.first { !it.offlineOnly }
                    if (waits()) mediaBridge.play()
                }
            }
            FailureAction.OPEN_SETTINGS -> {
                setShowNowPlayingSheet(false)
                setShowSettingsSheet(true)
            }
        }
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
            if (saysDeviceIsAway()) return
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
        val state = _uiState.value
        val shown = state.remoteQueueTracks.getOrNull(safeIdx)?.id?.takeIf { it.isNotBlank() }
        if (sendRemoteCommand(FfiConnectCommand.RemoveFromQueue(targetIdx, shown))) return
        val title = state.queueTracks.getOrNull(safeIdx)?.title ?: return
        val trackId = state.playback.queueTrackIds.getOrNull(safeIdx) ?: return
        offerQueueUndo(UndoMessage.Text(R.string.player_removed_song, title)) { key, onTaken ->
            queueCuts.cutEntry(key, safeIdx, trackId, onTaken)
        }
    }

    private fun offerQueueUndo(message: UndoMessage, cut: (key: String, onTaken: () -> Unit) -> Unit) {
        val key = "$UNDO_QUEUE:${nextQueueUndo++}"
        cut(key) {
            undoHost.offer(
                UndoOffer(
                    key = key,
                    message = message,
                    group = UNDO_QUEUE,
                    onUndo = { queueCuts.restore(key) },
                    onCommit = { queueCuts.forget(key) },
                ),
            )
        }
    }

    fun moveQueueItem(fromIndex: Int, toIndex: Int) {
        if (_uiState.value.isRemoteControlling) return
        mediaBridge.moveQueueItem(fromIndex, toIndex)
    }

    /** Keeps the song that plays and the ones before it. */
    fun clearUpNext() {
        val state = _uiState.value
        if (state.isRemoteControlling) return
        musicChosen()
        val count = state.effectiveQueueEntries.size - state.effectiveActiveDisplayIndex - 1
        if (count <= 0) return
        offerQueueUndo(UndoMessage.Count(R.plurals.player_cleared_songs, count), queueCuts::cutUpNext)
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
        if (!_uiState.value.isRemoteControlling || saysDeviceIsAway()) return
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
        if (!_uiState.value.isRemoteControlling || saysDeviceIsAway()) return
        val nextMuted = !_uiState.value.effectiveRemoteMuted
        _uiState.update { it.copy(optimisticRemoteMuted = nextMuted) }
        sendRemoteCommand(FfiConnectCommand.SetMute(nextMuted))
    }

    fun startTrackRadio() {
        if (_uiState.value.isRemoteControlling) {
            showNotice("Switch to this phone to start Track Radio")
            return
        }
        val trackId = _uiState.value.playback.currentTrackId ?: return
        showNotice("Starting track radio...")
        viewModelScope.launch {
            val started = mediaBridge.sendCustomActionAndAwait(AutoCustomActions.ACTION_START_RADIO, trackId)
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

    /** Fills a mix again. Its songs stay until the new ones are there. */
    fun refreshMix(slug: String) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured || _uiState.value.refreshingMixSlug != null) return
        val session = sessionGen.get()
        val gen = refreshMixGen.incrementAndGet()
        _uiState.update { it.copy(refreshingMixSlug = slug) }
        viewModelScope.launch {
            val texts = LocalizedContext.wrapSaved(appContext)
            fun failed(why: Throwable?) {
                android.util.Log.w("SoulbeetMix", "Refreshing $slug failed", why)
                val reason = texts.getString(R.string.errors_try_again)
                showNotice(texts.getString(R.string.mix_detail_refresh_failed_toast, reason), isError = true)
            }
            try {
                val done = apiClient.refreshContextualMix(cfg, slug)
                if (sessionGen.get() != session) return@launch
                val mix = done.getOrNull()
                if (mix == null) return@launch failed(done.exceptionOrNull())
                contextualMixesGen.incrementAndGet()
                val songs = resolveMixTracks(mix, onlyFresh = true)
                if (sessionGen.get() != session) return@launch
                val tracks = songs.getOrNull()
                if (tracks != null && _uiState.value.selectedMixDetail?.mix?.slug == slug) {
                    // The first load can still be under way with the old songs.
                    mixDetailJob?.cancel()
                    mixDetailGen.incrementAndGet()
                }
                _uiState.update { state ->
                    state.copy(
                        contextualMixes = state.contextualMixes.map { if (it.slug == slug) mix else it },
                        selectedMixDetail = state.selectedMixDetail?.let { open ->
                            if (open.mix.slug == slug) {
                                if (tracks == null) open.copy(mix = mix)
                                else open.copy(mix = mix, tracks = tracks, isLoading = false, error = null)
                            } else {
                                open
                            }
                        },
                    )
                }
                syncDiscoveryProgressPolling()
                if (tracks == null) return@launch failed(songs.exceptionOrNull())
                showConfirmation(texts.getString(R.string.mix_detail_refreshed_toast))
                // A kept mix downloads its new songs once the library knows them.
                viewModelScope.launch { syncAndRefreshPlaylists() }
            } finally {
                // After signing out, the next listener can be refreshing already.
                if (refreshMixGen.get() == gen) _uiState.update { it.copy(refreshingMixSlug = null) }
            }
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

    private suspend fun resolveMixTracks(mix: ContextualMixUi, onlyFresh: Boolean = false): Result<List<FfiTrack>> {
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
            if (onlyFresh) return Result.failure(remote.exceptionOrNull() ?: IllegalStateException("No songs"))
        }

        // Offline or network fallback: resolve from synced local playlist if available
        val syncedId = mix.navidromePlaylistId?.takeIf(String::isNotBlank)
            ?: _uiState.value.playlists.firstOrNull { listOf(mix).ofPlaylist(it.id) != null }?.id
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

        // A playlist can have the name of a section.
        (state.playbackOrigin as? PlaybackOrigin.Playlist)?.let { origin ->
            state.playlists.firstOrNull { it.id == origin.playlistId }?.let { pl ->
                setLibraryCategory(LibraryCategory.PLAYLISTS)
                selectTab(AppTab.LIBRARY)
                openPlaylistDetail(pl)
                return
            }
        }
        if (source.equals("Discovery Triage", ignoreCase = true) || source.equals("Discovery", ignoreCase = true)) {
            selectTab(AppTab.DISCOVER)
            return
        }
        if (isFavoritesName(source)) {
            setLibraryCategory(LibraryCategory.STARRED)
            selectTab(AppTab.LIBRARY)
            return
        }
        if (source.equals("Cached", ignoreCase = true) || source.equals("Offline Downloaded", ignoreCase = true)) {
            setLibraryCategory(LibraryCategory.OFFLINE)
            selectTab(AppTab.LIBRARY)
            return
        }
        (state.playbackOrigin as? PlaybackOrigin.Playlist)?.let { origin ->
            state.playlists.firstOrNull { it.id == origin.playlistId }?.let { pl ->
                setLibraryCategory(LibraryCategory.PLAYLISTS)
                selectTab(AppTab.LIBRARY)
                openPlaylistDetail(pl)
                return
            }
        }
        if (source.isNotEmpty()) {
            val named = state.playlists.filter { it.name.equals(source, ignoreCase = true) }
            // Without an origin only the title is known, and a playlist of the listener can have the same one.
            val own = named.firstOrNull { it.kind == "user" && state.playbackOrigin !is PlaybackOrigin.Mix }
            state.contextualMixes.firstOrNull { own == null && it.title.equals(source, ignoreCase = true) }?.let { mix ->
                openMixDetail(mix)
                return
            }
            (own ?: named.firstOrNull())?.let { pl ->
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

    val decisions = SongDecisions(act = ::decide)

    /** Every button, swipe and menu entry that decides about a song ends here. */
    private fun decide(song: DecisionSong, asked: SongDecision) {
        val state = _uiState.value
        val decision =
            if (asked == SongDecision.FAVORITE && song.isDiscovery) SongDecision.FAVORITE_AND_KEEP else asked
        if (decision != SongDecision.RADIO && state.waitsForDeviceOf(song.ids) && saysDeviceIsAway()) return
        val known = song.copy(
            discoveryTrackId = song.discoveryTrackId
                ?: state.effectiveDiscoveryInfo?.takeIf { it.songId == song.trackId }?.id
                ?: state.discoveryTracks.firstOrNull { it.songId == song.trackId }?.id,
        )
        if (song.isDiscovery && known.ids.isEmpty()) {
            showNotice(savedLanguageString(R.string.discover_preview_pending))
            return
        }
        // Keeping a song that was just dropped takes the Drop back first, unless another device was told of it.
        val keeps = decision == SongDecision.KEEP || decision == SongDecision.FAVORITE_AND_KEEP
        if (keeps && !state.isShownThere(known.trackId)) {
            state.removals.firstOrNull { it.mode == PendingDropMode.DropDiscovery && it.ids.any(known.ids::contains) }
                ?.let { undoHost.undo(it.undoKey) }
        }
        if (!decisions.takes(known, decision)) return
        when (decision) {
            SongDecision.DROP -> when {
                !song.isDiscovery -> requestLibraryTrackRemoval(song.trackId, song.title, song.artist)
                // A second press must not cut short the time to undo the first.
                !state.isDecisionOff(known) && decisions.begin(known, decision) ->
                    dropDiscoveryTrackWithUndo(known.trackId, known.title, known.discoveryTrackId)
            }
            SongDecision.REMOVE -> requestLibraryTrackRemoval(song.trackId, song.title, song.artist)
            SongDecision.KEEP -> keepPick(known, favorite = false)
            SongDecision.FAVORITE_AND_KEEP -> keepPick(known, favorite = true)
            SongDecision.FAVORITE -> toggleStarTrack(song.trackId, song.isStarred)
            SongDecision.RADIO ->
                if (state.isRemoteControlling || song.trackId == state.playback.currentTrackId) startTrackRadio()
        }
    }

    /** Keeps a Discovery song, [favorite] also as a favorite. Without a connection it counts all the same. */
    private fun keepPick(song: DecisionSong, favorite: Boolean) {
        val decision = if (favorite) SongDecision.FAVORITE_AND_KEEP else SongDecision.KEEP
        if (_uiState.value.isDecisionOff(song) || !decisions.begin(song, decision)) return
        val before = _uiState.value
        hiddenTriageIds.update { it + song.ids }
        // What is being read right now is from before the decision.
        librarySnapshotGen.incrementAndGet()
        // With its heart it is one press among the others of that heart.
        val press = if (favorite) {
            undoHost.withdraw(heartKey(song.trackId))
            heartPresses.add(song.trackId) { showHeart(it, song.trackId, starred = true) }
        } else {
            null
        }
        showKept(song, favorite)
        val save: suspend () -> Boolean = {
            withContext(ioDispatcher) {
                runCatching {
                    checkNotNull(coreClientProvider()).enqueueMutation(
                        if (favorite) {
                            FfiOutboxMutation.Star(song.trackId, song.discoveryTrackId)
                        } else {
                            FfiOutboxMutation.Keep(song.trackId, song.discoveryTrackId, targetFolderId = null)
                        },
                    )
                    runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext) }
                }.isSuccess
            }
        }
        viewModelScope.launch {
            val saved = if (press == null) save() else heartPresses.save(press, save)
            decisions.end(song)
            if (!saved) {
                hiddenTriageIds.update { it - song.ids }
                decisions.cameBack()
                _uiState.update {
                    restoreStarToggle(it, before, song.trackId, song.isStarred).copy(keptSongs = it.keptSongs - song.trackId)
                }
                showOnPlayer(song.trackId, isPending = true, isStarred = song.isStarred)
                val words = LocalizedContext.wrapSaved(appContext)
                val reason = words.getString(R.string.errors_try_again)
                showNotice(words.getString(R.string.player_keep_failed, song.title, reason), isError = true)
                refreshLibrarySnapshot()
                return@launch
            }
            refreshLibrarySnapshot()
            hiddenTriageIds.update { it - song.ids }
        }
    }

    /** The song is a library song now, everywhere it is shown. */
    private fun showKept(song: DecisionSong, favorite: Boolean) {
        _uiState.update { state ->
            val starred = if (favorite) applyOptimisticStarToRemoteState(state, song.trackId, starred = true) else state
            patchTrackAcrossUiState(
                state = starred,
                songId = song.trackId,
                starred = if (favorite) true else null,
                rating = null,
                kept = true,
                dropped = false,
            ).copy(
                triageDeck = starred.triageDeck.filterNot { it.discovery.id in song.ids || it.discovery.songId in song.ids },
                keptSongs = starred.keptSongs + song.trackId,
            )
        }
        showOnPlayer(song.trackId, isPending = false, isStarred = song.isStarred || favorite)
    }

    private fun showOnPlayer(songId: String, isPending: Boolean, isStarred: Boolean) {
        _uiState.update { state ->
            if (state.playback.currentTrackId != songId) return@update state
            state.copy(playback = state.playback.copy(isPendingDiscovery = isPending, isStarred = isStarred))
        }
        _uiState.value.playback.takeIf { it.currentTrackId == songId }?.toTrackActionContext()?.let { shown ->
            mediaRepository.updateTrackContext(shown.copy(isPendingDiscovery = isPending, isStarred = isStarred))
        }
    }

    internal fun dropDiscoveryTrackWithUndo(
        trackId: String,
        title: String,
        discoveryTrackId: String? = null,
    ) {
        val guardKeys = listOfNotNull(trackId, discoveryTrackId)
            .filter { it.isNotBlank() }
            .distinct()
        if (guardKeys.isEmpty()) return
        val action = PendingDropAction(trackId, title, discoveryTrackId, PendingDropMode.DropDiscovery)
        if (waitsForUndo(action.ids)) return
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
        removeWithUndo(action)
    }

    /** The song can still be brought back, or its removal is on its way. */
    private fun waitsForUndo(ids: Set<String>): Boolean =
        _uiState.value.removals.any { waiting -> waiting.ids.any { it in ids } }

    /** Takes the song out of the queue now. The server hears of it when Undo is over. */
    private fun removeWithUndo(action: PendingDropAction) {
        if (waitsForUndo(action.ids)) return
        val key = action.undoKey
        val cfg = _uiState.value.config
        _uiState.update { it.copy(removals = it.removals + action) }
        var there: TakenThere? = null
        if (action.trackId.isNotBlank()) {
            // Registered first, so that Endless cannot pick the song again.
            mediaRepository.addPendingDropTrackId(action.trackId)
            val state = _uiState.value
            if (state.isRemoteControlling) {
                there = takeOutThere(state, action.trackId)
            } else {
                queueCuts.cutCopies(key, action.trackId)
            }
        }
        undoHost.offer(
            UndoOffer(
                key = key,
                message = action.message,
                group = if (action.mode == PendingDropMode.DropDiscovery) UNDO_DROPS else UNDO_DELETIONS,
                alone = action.mode == PendingDropMode.DropDiscovery,
                onUndo = { undoRemoval(action, there) },
                onCommit = { if (there?.sent?.await() != false) commitDropMutation(action) },
                onLeave = {
                    if (there?.sent?.await() != false) {
                        sendLastRemoval(cfg, action)
                    } else {
                        waitingRemovals.forget(accountOf(cfg), action)
                    }
                },
            ),
        )
        if (action.mode == PendingDropMode.DropDiscovery) waitingRemovals.remember(accountOf(cfg), action)
        there?.let { takeBackUnlessSent(action, it) }
    }

    /** A song that still plays on the other device is not dropped behind its back. */
    private fun takeBackUnlessSent(action: PendingDropAction, there: TakenThere) {
        viewModelScope.launch {
            if (there.sent.await() || action !in _uiState.value.removals) return@launch
            undoHost.withdraw(action.undoKey)
            showAgain(action)
            showNotReached(there.device.name)
        }
    }

    /** Null when the song stands in no row of the controlled device. */
    private fun takeOutThere(state: AppUiState, songId: String): TakenThere? {
        val device = state.controlledDevice ?: return null
        val removals = state.removalsThere(listOf(songId))
        if (removals.isEmpty()) return null
        musicChosen()
        return TakenThere(device, removals.size, remoteCommands.send(device.deviceId, removals))
    }

    /** Undo puts the song back where it was on the device it left, whichever is controlled by then. */
    private suspend fun bringBackThere(there: TakenThere, songId: String): Boolean {
        if (!there.sent.await()) return true
        if (!_uiState.value.connectState.shows(there.device.deviceId)) return false
        val back = FfiConnectCommand.EnqueueNext(listOf(songId), takenOut = there.copies.toUInt())
        return remoteCommands.send(there.device.deviceId, listOf(back)).await()
    }

    private fun accountOf(cfg: PersistedAppConfig) =
        ShareNotificationStateStore.scopeKey(cfg.serverUrl, cfg.username)

    /** The app closes or the session ends, so the outbox is too late for what is still open. */
    private suspend fun sendLastRemoval(cfg: PersistedAppConfig, action: PendingDropAction) {
        if (cfg.offlineOnly || !apiClient.sendRemoval(cfg, action)) return
        waitingRemovals.forget(accountOf(cfg), action)
        if (action.leavesLists && action.trackId.isNotBlank()) {
            runCatching { coreClientProvider()?.deleteTracksLocal(listOf(action.trackId)) }
        }
    }

    /** Sends what can still be undone and writes it down until that got through. */
    private fun leaveRemovals(cfg: PersistedAppConfig): Job {
        _uiState.value.removals
            .filter { undoHost.isOpen(it.undoKey) }
            .forEach { waitingRemovals.remember(accountOf(cfg), it) }
        return undoHost.leave().also { waitingRemovals.leaving = it }
    }

    /**
     * Gives the server what is left while the sign-in still counts. The library of this device goes
     * with the session, so what does not get through is given up. Returns what the listener has to
     * hear about that.
     */
    private suspend fun endRemovals(cfg: PersistedAppConfig): String? {
        val account = accountOf(cfg)
        val leaving = leaveRemovals(cfg)
        val core = coreClientProvider()
        withTimeoutOrNull(UndoHost.LEAVE_LIMIT_MS) {
            // Every press of a heart is written down first.
            heartPresses.afterThem { }
            runCatching { core?.drainOutboxLast() }
        }
        leaving.join()
        val noted = waitingRemovals.ofAccount(account)
        val changes = runCatching { core?.pendingOutbox() }.getOrNull().orEmpty()
            .count { row -> row.kind != "drop" || noted.none { it.trackId == row.songId } }
        // A deletion may have arrived without an answer. As long as the server cannot tell, its note
        // stays for the next sign-in of this listener.
        val doubtful = noted.filter { it.mode == PendingDropMode.DeleteFromLibrary && !cfg.offlineOnly }
        val there = ConcurrentHashMap<PendingDropAction, Boolean>()
        withContext(ioDispatcher) {
            withTimeoutOrNull(LAST_QUESTION_MS) {
                doubtful.forEach { action ->
                    launch { apiClient.hasSong(cfg, action.trackId)?.let { there[action] = it } }
                }
            }
        }
        val settled = noted.filter { it !in doubtful || there.containsKey(it) }
        settled.forEach { waitingRemovals.forget(account, it) }
        _uiState.update { it.copy(removals = emptyList()) }
        val lost = changes + settled.count { there[it] != false }
        if (lost == 0) return null
        return LocalizedContext.wrapSaved(appContext).resources
            .getQuantityString(R.plurals.undo_changes_not_saved, lost, lost)
    }

    /**
     * Takes up what the last run left. Drops go on their way, deletions never do: of those the
     * listener hears once the server says that the song is still there.
     */
    internal suspend fun settleWaitingRemovals(cfg: PersistedAppConfig) {
        settling.withLock {
            waitingRemovals.leaving?.join()
            val core = coreClientProvider() ?: return
            val account = accountOf(cfg)
            val (drops, others) = withContext(ioDispatcher) { waitingRemovals.ofAccount(account) }
                .filterNot { waitsForUndo(it.ids) }
                .partition { it.mode == PendingDropMode.DropDiscovery }
            drops.forEach { commitDropMutation(it) }
            // The next look at the app asks about the others, because each is told only once.
            if (cfg.offlineOnly || !SoulbeetApplication.isAppInForeground.value) return
            val there = others.filterNot { isOnItsWay(core, it) }.mapNotNull { action ->
                val isThere = action.mode == PendingDropMode.UnstarAndHide ||
                    (apiClient.hasSong(cfg, action.trackId) ?: return@mapNotNull null)
                action to isThere
            }
            // What was refused in this run is told with its reason and has no note after that.
            showRefusedChanges(core)
            // A new sync can end this one wherever it waits. From here it waits for nothing.
            val lost = there.filter { (action, _) -> waitingRemovals.forget(account, action) }
                .filter { (action, isThere) -> isThere && !waitsForUndo(action.ids) }
                .map { (action, _) -> action }
            notRemovedNotice(LocalizedContext.wrapSaved(appContext), lost)?.let(::showNotice)
        }
    }

    /** Whether a Drop or deletion of the song still waits for the server. */
    private suspend fun isOnItsWay(core: CoreClient, action: PendingDropAction): Boolean =
        runCatching { core.pendingOutbox() }.getOrNull()
            ?.any { it.kind == "drop" && it.songId == action.trackId } ?: true

    private fun showAgain(action: PendingDropAction) {
        waitingRemovals.forget(accountOf(_uiState.value.config), action)
        _uiState.update { it.copy(removals = it.removals - action) }
        if (action.trackId.isNotBlank()) {
            mediaRepository.removePendingDropTrackId(action.trackId)
            queueCuts.restore(action.undoKey)
        }
        hiddenTriageIds.update { it - setOfNotNull(action.trackId, action.discoveryTrackId) }
        decisions.undone(action.ids)
        viewModelScope.launch { refreshLibrarySnapshot() }
    }

    private fun undoRemoval(action: PendingDropAction, there: TakenThere?) {
        // The player forgets the place when another queue takes over.
        val returnsHere = action.undoKey in queueCuts.openCuts.value
        showAgain(action)
        if (there == null) {
            showUndone(action, returnsHere)
        } else {
            if (there.device.deviceId == _controlledDeviceId.value) musicChosen()
            viewModelScope.launch { showUndone(action, bringBackThere(there, action.trackId)) }
        }
    }

    private fun showUndone(action: PendingDropAction, inQueue: Boolean) {
        val message = if (action.mode == PendingDropMode.DropDiscovery && !inQueue) {
            R.string.undo_back_in_discover
        } else {
            R.string.undo_restored
        }
        showNotice(savedLanguageString(message, action.title))
    }

    fun undo(key: String) {
        undoHost.undo(key)
    }

    internal fun toggleStarTrack(trackId: String, currentlyStarred: Boolean, discoveryTrackId: String? = null) {
        val nextStarred = !currentlyStarred
        // It replaces a press that can still be undone.
        undoHost.withdraw(heartKey(trackId))
        pressHeart(trackId, nextStarred) { saveHeart(trackId, nextStarred, discoveryTrackId) }
    }

    /** The heart of a song in Quick Play. A song that leaves the list with it can come back. */
    fun toggleQuickPlayHeart(track: FfiTrack) {
        if (heartWaitsForDevice(track.id)) return
        val leaves = track.starred &&
            showHeart(_uiState.value, track.id, starred = false).recentTracks.none { it.id == track.id }
        if (leaves) takeOffFavorites(track) else toggleStarTrack(track.id, track.starred)
    }

    /** Takes a song out of the list of favorites. The server hears of it when Undo is over. */
    fun takeOffFavorites(track: FfiTrack) {
        if (heartWaitsForDevice(track.id)) return
        val before = _uiState.value
        val back: (AppUiState) -> AppUiState = { restoreStarToggle(it, before, track.id, wasStarred = true) }
        undoHost.offer(
            UndoOffer(
                key = heartKey(track.id),
                message = UndoMessage.Text(R.string.undo_unfavorited, track.title),
                group = UNDO_HEARTS,
                onUndoneElsewhere = {
                    heartPresses.addSaved(track.id, back)
                    _uiState.update(back)
                },
                onUndo = {
                    pressHeart(track.id, starred = true, show = back) { saveHeart(track.id, starred = true, null) }
                },
                onCommit = { sendHeart(track.id) },
                onLeave = { sendHeart(track.id) },
            ),
        )
        pressHeart(track.id, starred = false) { takeHeartOff(track.id) }
    }

    /** The player shows a heart again. It was set in the notification, the widget or the car if the store has it. */
    private fun endUndoOfHeartSetAgain(trackId: String) {
        viewModelScope.launch {
            val core = coreClientProvider() ?: return@launch
            var isBack = false
            heartPresses.afterThem {
                isBack = withContext(ioDispatcher) { runCatching { core.getTrack(trackId)?.starred == true }.getOrDefault(false) }
            }
            if (isBack && !heartPresses.waitsFor(trackId)) undoHost.undoneElsewhere(heartKey(trackId))
        }
    }

    private fun heartWaitsForDevice(trackId: String) =
        _uiState.value.waitsForDeviceOf(setOf(trackId)) && saysDeviceIsAway()

    private fun heartKey(trackId: String) = "heart:$trackId"

    private fun pressHeart(
        trackId: String,
        starred: Boolean,
        show: (AppUiState) -> AppUiState = {
            showHeart(applyOptimisticStarToRemoteState(it, trackId, starred), trackId, starred)
        },
        save: suspend () -> Boolean,
    ) {
        val prevState = _uiState.value
        val press = heartPresses.add(trackId, show)
        _uiState.update(show)
        viewModelScope.launch {
            if (heartPresses.save(press, save)) {
                settleHeart(trackId, starred)
                return@launch
            }
            if (!heartPresses.waitsFor(trackId)) {
                undoHost.withdraw(heartKey(trackId))
                _uiState.update { state -> restoreStarToggle(state, prevState, trackId, !starred) }
            }
            val title = prevState.findStarSource(trackId)?.title
                ?: prevState.starredTracks.firstOrNull { it.id == trackId }?.title
                ?: prevState.effectivePlayback.title
            showHeartFailed(title, starred, R.string.player_heart_reason_unsaved)
        }
    }

    /** The screens show the heart already. The other favorites are read again with the next sync. */
    private suspend fun settleHeart(trackId: String, starred: Boolean) {
        val core = coreClientProvider() ?: return
        val (song, waiting) = withContext(ioDispatcher) {
            val song = if (starred) runCatching { core.getTrack(trackId) }.getOrNull() else null
            song to runCatching { core.outboxSummary() }.getOrNull()
        }
        _uiState.update { state ->
            val isMissing = song != null && !heartPresses.waitsFor(trackId) && state.starredTracks.none { it.id == trackId }
            state.copy(
                starredTracks = if (isMissing) listOfNotNull(song) + state.starredTracks else state.starredTracks,
                outboxSummary = waiting ?: state.outboxSummary,
            )
        }
    }

    private suspend fun takeHeartOff(trackId: String): Boolean {
        val core = coreClientProvider()
        val saved = withContext(ioDispatcher) {
            runCatching { checkNotNull(core).takeHeartOffWithUndo(trackId) }.isSuccess
        }
        if (saved) {
            drainOutboxSoon()
            showHeartInPlayer(trackId, starred = false)
        }
        return saved
    }

    /** Undo is over. */
    private suspend fun sendHeart(trackId: String) {
        val core = coreClientProvider() ?: return
        heartPresses.afterThem { withContext(ioDispatcher) { runCatching { core.sendHeart(trackId) } } }
        drainOutboxSoon()
    }

    private suspend fun drainOutboxSoon() {
        withContext(ioDispatcher) {
            runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext) }
        }
    }

    private suspend fun saveHeart(trackId: String, starred: Boolean, discoveryTrackId: String?): Boolean {
        val mutation = if (starred) {
            FfiOutboxMutation.Star(songId = trackId, discoveryTrackId = discoveryTrackId)
        } else {
            FfiOutboxMutation.Unstar(songId = trackId, discoveryTrackId = discoveryTrackId)
        }
        val core = coreClientProvider()
        val saved = withContext(ioDispatcher) {
            runCatching { checkNotNull(core).enqueueMutation(mutation) }.isSuccess
        }
        if (!saved) return false
        drainOutboxSoon()
        // The media service follows this on the lock screen and in the car.
        showHeartInPlayer(trackId, starred)
        return true
    }

    private fun showHeartInPlayer(trackId: String, starred: Boolean) {
        val playback = _uiState.value.playback
        if (playback.currentTrackId != trackId) return
        playback.toTrackActionContext()?.let { ctx ->
            SoulbeetMediaRepository.shared.updateTrackContext(
                ctx.copy(
                    isStarred = starred,
                    isPendingDiscovery = if (starred) false else ctx.isPendingDiscovery,
                ),
            )
        }
    }

    private fun showHeartFailed(title: String, starred: Boolean, reason: Int) {
        val context = LocalizedContext.wrapSaved(appContext)
        val text = if (starred) R.string.player_heart_add_failed else R.string.player_heart_remove_failed
        showNotice(context.getString(text, title, context.getString(reason)), isError = true)
    }

    private val refusals = Mutex()

    /**
     * Turns back what the server refused since the last time, however long ago it was sent, and says
     * why, each once. So it waits until somebody sees the app. True if something was turned back.
     */
    internal suspend fun showRefusedChanges(core: CoreClient): Boolean = refusals.withLock {
        if (isClosed || !SoulbeetApplication.isAppInForeground.value) return@withLock false
        val (keeps, hearts, deletions) = withContext(ioDispatcher) {
            Triple(
                runCatching { core.takeRefusedDecisions() }.getOrDefault(emptyList()),
                runCatching { core.takeRefusedHearts() }.getOrDefault(emptyList()),
                runCatching { core.takeRefusedDeletions() }.getOrDefault(emptyList()),
            )
        }
        if (keeps.isEmpty() && hearts.isEmpty() && deletions.isEmpty()) return@withLock false
        for (heart in hearts) {
            if (!heartPresses.waitsFor(heart.songId)) {
                _uiState.update { showHeart(it, heart.songId, !heart.starred) }
                showHeartInPlayer(heart.songId, !heart.starred)
            }
        }
        if (keeps.isNotEmpty() || hearts.any { it.starred }) {
            // A song that its Keep or its heart was to keep waits for a decision again.
            val picks = withContext(ioDispatcher) {
                runCatching { core.listDiscoveryTriage(pendingOnly = true) }.getOrDefault(emptyList())
            }
            keeps.filter { it.waitsAgain }.forEach { waitAgain(it.songId, it.discoveryTrackId, picks) }
            for (heart in hearts) {
                val pick = picks.firstOrNull { it.songId == heart.songId }
                if (pick != null && !heartPresses.waitsFor(heart.songId)) waitAgain(heart.songId, pick.id, picks)
            }
            decisions.cameBack()
        }
        deletions.forEach { bringBackDeleted(it.songId) }
        // The server may know more, for example that the song is gone.
        if (keeps.isNotEmpty() || deletions.isNotEmpty()) scheduleCoreDomainSync()
        val words = LocalizedContext.wrapSaved(appContext)
        val notKept = when (keeps.size) {
            0 -> null
            1 -> words.getString(R.string.player_keep_failed, keeps.single().title, words.getString(R.string.errors_try_again))
            else -> words.getString(R.string.player_decisions_failed)
        }
        val told = listOfNotNull(undeletedText(words, deletions), notKept, heartsBackText(words, hearts))
        showNotice(told.joinToString(" "), isError = true)
        true
    }

    /** The song waits for its decision again. Its heart and its stars stay. */
    private fun waitAgain(songId: String, discoveryTrackId: String?, picks: List<FfiDiscoveryTrack>) {
        hiddenTriageIds.update { it - setOfNotNull(songId, discoveryTrackId) }
        _uiState.update { state ->
            patchTrackAcrossUiState(
                state = state, songId = songId, starred = null, rating = null, kept = null, dropped = false,
                restoreDiscovery = true,
            ).copy(
                keptSongs = state.keptSongs - songId,
                remoteDiscoveryInfo = if (state.remoteTrackDetails?.id == songId) {
                    picks.firstOrNull { it.songId == songId }
                } else {
                    state.remoteDiscoveryInfo
                },
            )
        }
        showOnPlayer(songId, isPending = true, isStarred = _uiState.value.playback.isStarred)
    }

    /** The song returns to the queue it left, and the next start has nothing to tell about it. */
    private fun bringBackDeleted(songId: String) {
        mediaRepository.removePendingDropTrackId(songId)
        val account = accountOf(_uiState.value.config)
        waitingRemovals.ofAccount(account)
            .filter { it.trackId == songId && it.mode == PendingDropMode.DeleteFromLibrary }
            .forEach { action ->
                queueCuts.restore(action.undoKey)
                waitingRemovals.forget(account, action)
            }
    }

    private fun setFavoritesOutdated(outdated: Boolean) =
        _uiState.update { it.copy(favorites = it.favorites.copy(outdated = outdated)) }

    fun rateTrack(trackId: String, rating: Int, discoveryTrackId: String? = null) {
        val clamped = rating.coerceIn(0, 5)
        if (_uiState.value.waitsForDeviceOf(setOfNotNull(trackId, discoveryTrackId)) && saysDeviceIsAway()) return
        if (oneStarRatings.pressedAgain(trackId, clamped)) return
        val playing = _uiState.value.effectivePlayback.takeIf { it.currentTrackId == trackId }
        val title = playing?.title.orEmpty()
        val press = oneStarRatings.press(trackId)
        val core = coreClientProvider()
        // Only the core says when off can be relied on. A pick that waits for a decision is never
        // deleted for its stars.
        val deletion = core?.oneStarDeletion()
        if (clamped == 1 && core != null && deletion != false && playing?.isPendingDiscovery != true) {
            oneStarRatings.hold(trackId, title, playing?.userRating, certain = deletion == true, press) {
                if (coreClientProvider() === core) {
                    val before = showRating(trackId, clamped)
                    saveRating(core, trackId, title, clamped, discoveryTrackId, press, before)
                }
            }
            return
        }
        val before = showRating(trackId, clamped)
        if (core == null) return
        viewModelScope.launch { saveRating(core, trackId, title, clamped, discoveryTrackId, press, before) }
    }

    /** Shows a rating in every list and answers what was there before. */
    private fun showRating(trackId: String, rating: Int): AppUiState {
        val before = _uiState.value
        _uiState.update { state ->
            patchTrackAcrossUiState(
                state = applyOptimisticRatingToRemoteState(
                    state = state,
                    trackId = trackId,
                    rating = rating,
                ),
                songId = trackId,
                starred = null,
                rating = rating,
                kept = null,
                dropped = false,
            )
        }
        return before
    }

    private suspend fun saveRating(
        core: CoreClient,
        trackId: String,
        title: String,
        rating: Int,
        discoveryTrackId: String?,
        press: Long,
        prevState: AppUiState,
    ) {
        val enqueueResult = oneStarRatings.send(trackId, rating, press) {
            withContext(ioDispatcher) {
                runCatching {
                    core.enqueueMutation(
                        FfiOutboxMutation.Rate(
                            songId = trackId,
                            rating = rating.toUByte(),
                            discoveryTrackId = discoveryTrackId,
                        ),
                    )
                }
            }
        } ?: return
        if (enqueueResult.isFailure) {
            takeRatingBack(trackId, title, prevState)
            return
        }
        // The rating is stored and will be sent, whether or not that can be scheduled now.
        withContext(ioDispatcher) {
            runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext) }
        }
        if (_uiState.value.playback.currentTrackId == trackId) {
            _uiState.value.playback.toTrackActionContext()?.let { ctx ->
                SoulbeetMediaRepository.shared.updateTrackContext(
                    ctx.copy(userRating = rating),
                )
            }
        }
        refreshLibrarySnapshot()
    }

    private fun takeRatingBack(trackId: String, title: String, prevState: AppUiState) {
        val prevRating = prevState.currentTrackDetails?.takeIf { it.id == trackId }?.userRating?.toInt()
            ?: prevState.remoteTrackDetails?.takeIf { it.id == trackId }?.userRating?.toInt()
            ?: prevState.selectedContainer?.tracks?.firstOrNull { it.id == trackId }?.userRating?.toInt()
            ?: prevState.libraryTracks.firstOrNull { it.id == trackId }?.userRating?.toInt()
        _uiState.update { state ->
            val rolledBack = if (prevRating != null) {
                patchTrackAcrossUiState(
                    state = state,
                    songId = trackId,
                    starred = null,
                    rating = prevRating,
                    kept = null,
                    dropped = false,
                )
            } else {
                state
            }
            rolledBack.copy(
                remoteTrackDetails = if (state.remoteTrackDetails?.id == trackId) {
                    prevState.remoteTrackDetails
                } else {
                    state.remoteTrackDetails
                },
                remoteQueueTracks = if (prevState.remoteQueueTracks.any { it.id == trackId }) {
                    prevState.remoteQueueTracks
                } else {
                    state.remoteQueueTracks
                },
            )
        }
        val words = LocalizedContext.wrapSaved(appContext)
        if (title.isNotEmpty()) {
            showNotice(
                words.getString(R.string.player_rating_failed, title, words.getString(R.string.errors_try_again)),
                isError = true,
            )
        }
    }

    /** Opens the removal sheet at once. It offers nothing before the server has checked the song. */
    fun requestLibraryTrackRemoval(songId: String, title: String, artist: String) {
        if (waitsForUndo(setOf(songId))) return
        val asked = SongRemovalUi(songId, title, artist)
        songGuardPreviewJob?.cancel()
        _uiState.update { it.copy(songRemoval = asked) }
        songGuardPreviewJob = viewModelScope.launch {
            val cfg = _uiState.value.config
            fun fallback(reason: Int) = DeleteGuardPreviewUi(
                songId = songId,
                trackTitle = title,
                trackArtist = artist,
                isPendingDiscovery = false,
                discoveryTrackId = null,
                canDelete = false,
                soleOwner = false,
                otherListeners = emptyList(),
                ownPlaylists = emptyList(),
                blockReason = LocalizedContext.wrapSaved(appContext).getString(reason),
                offlineFallback = true,
            )

            val preview = if (cfg.offlineOnly || !cfg.isConfigured) {
                fallback(R.string.android_sound_offline_title)
            } else {
                apiClient.fetchGuardPreview(cfg, songId, title, artist).getOrElse {
                    fallback(R.string.android_guard_check_failed)
                }
            }
            // Cancelled, or another song is asked for by now.
            _uiState.update { if (it.songRemoval === asked) it.copy(songRemoval = asked.copy(preview = preview)) else it }
        }
    }

    fun dismissGuardSheet() {
        songGuardPreviewJob?.cancel()
        songGuardPreviewJob = null
        _uiState.update { it.copy(songRemoval = null) }
    }

    /** The deletions that run, whether their sheet is open or not. */
    private val runningAlbumDeletions = mutableMapOf<String, AlbumDeletionUi>()

    /**
     * Opens the deletion sheet at once. It offers nothing before the server has checked the album.
     * An album that is being deleted shows its running deletion.
     */
    fun requestAlbumDeletion(albumId: String, albumName: String, artistName: String) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice(LocalizedContext.wrapSaved(appContext).getString(R.string.discover_offline_only_active), isError = true)
            return
        }
        albumGuardPreviewJob?.cancel()
        val gen = albumGuardPreviewGen.incrementAndGet()
        val running = runningAlbumDeletions[albumId]
        _uiState.update { it.copy(albumDeletion = running ?: AlbumDeletionUi(albumId, albumName, artistName)) }
        if (running != null) return
        albumGuardPreviewJob = viewModelScope.launch {
            val outcome = apiClient.fetchAlbumGuardPreview(cfg, albumId, albumName, artistName)
            // Cancelled, or another album is asked for by now.
            if (albumGuardPreviewGen.get() != gen) return@launch
            val preview = outcome.getOrNull()?.takeIf { it.albumId == albumId }
            _uiState.update { it.copy(albumDeletion = it.albumDeletion?.copy(preview = preview).takeIf { preview != null }) }
            if (preview == null) {
                showNotice(LocalizedContext.wrapSaved(appContext).getString(R.string.guard_check_failed), isError = true)
            }
        }
    }

    /** A deletion that runs goes on. */
    fun dismissAlbumGuardSheet() {
        albumGuardPreviewJob?.cancel()
        albumGuardPreviewJob = null
        albumGuardPreviewGen.incrementAndGet()
        _uiState.update { it.copy(albumDeletion = null) }
    }

    fun confirmAlbumDeletion(preview: AlbumDeleteGuardPreviewUi) {
        if (preview.isHardBlocked) {
            _uiState.update { it.copy(albumDeletion = null) }
            return
        }
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice(LocalizedContext.wrapSaved(appContext).getString(R.string.discover_offline_only_active), isError = true)
            return
        }
        val albumId = preview.albumId
        if (albumId in runningAlbumDeletions) return
        fun showRunning(looking: Boolean) {
            val running = AlbumDeletionUi(albumId, preview.albumName, preview.artist, preview, busy = true, looking = looking)
            runningAlbumDeletions[albumId] = running
            _uiState.update { if (it.albumDeletion?.albumId == albumId) it.copy(albumDeletion = running) else it }
        }
        showRunning(looking = false)
        val protectOnly = preview.isProtectAll
        val session = sessionGen.get()
        viewModelScope.launch {
            var found: AlbumDeleteGuardPreviewUi? = null
            try {
                val idempotencyKey = "drop-album-$albumId-${System.currentTimeMillis()}"
                var result = dropAlbumAction(cfg, albumId, idempotencyKey, protectOnly)
                if (sessionGen.get() != session) return@launch
                val failure = result.exceptionOrNull()
                var gone = emptyList<String>()
                if (failure is ServerAnswerException && failure.refused) {
                    found = preview
                } else if (failure != null) {
                    // Hiding deletes nothing, so nobody has to know that the app still looks.
                    showRunning(looking = !protectOnly)
                    val songs = coreClientProvider()?.let { songsOfAlbum(it, albumId) }.orEmpty()
                    for (pause in deletionLooks(failure.serverIsAway() && !protectOnly)) {
                        delay(pause)
                        val left = songsLeftAfterDeletion(albumId)
                        // What the first check found can be too much by now.
                        found = if (left == null) null else {
                            apiClient.fetchAlbumGuardPreview(cfg, albumId, preview.albumName, preview.artist)
                                .getOrNull()?.takeIf { it.albumId == albumId }
                        }
                        if (sessionGen.get() != session) return@launch
                        gone = songs - left.orEmpty().toSet()
                        // Navidrome still lists the songs until its next scan.
                        if (left == null || (gone.isNotEmpty() && found?.removableTracks == 0)) {
                            found = null
                            result = Result.success(
                                AlbumCurationResultUi(
                                    albumId = albumId,
                                    albumName = preview.albumName,
                                    deletedTracks = gone.size,
                                    droppedDiscoveryTracks = 0,
                                    protectedTracks = 0,
                                    blockedTracks = left.orEmpty().size,
                                    deletedSongIds = gone,
                                    protectedSongIds = emptyList(),
                                    blockedSongIds = left.orEmpty(),
                                ),
                            )
                            break
                        }
                    }
                }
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
                                albums = if (fullAlbumRemoved) {
                                    state.albums.filterNot { it.id == preview.albumId }
                                } else {
                                    state.albums
                                },
                                quickResume = if (fullAlbumRemoved) {
                                    state.quickResume.filterNot {
                                        it.id == "al:${preview.albumId}" ||
                                            it.id == "alb:${preview.albumId}" ||
                                            it.id == "album:${preview.albumId}"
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
                                albumDeletion = state.albumDeletion?.takeUnless { it.albumId == preview.albumId },
                            )
                        }
                        showNotice(res.words(LocalizedContext.wrapSaved(appContext), preview.albumName))
                        refreshLibrarySnapshot()
                        // The copies of the deleted songs leave room for downloads that wait for it.
                        runCatching { startKeptDownloadsAction() }
                    },
                    onFailure = { err ->
                        android.util.Log.w("SoulbeetAlbum", "Deleting $albumId failed", err)
                        purgeAlbumDeletionFromQueue(gone, emptySet())
                        val stillThere = found != null && !(err is ServerAnswerException && err.refused)
                        val words = err.deletionWords(LocalizedContext.wrapSaved(appContext), preview.albumName, stillThere)
                        showNotice(words, isError = true)
                    },
                )
            } finally {
                if (sessionGen.get() == session) {
                    runningAlbumDeletions.remove(albumId)
                    // The listener can have left the sheet by now, and asked about another album.
                    _uiState.update { state ->
                        val asked = state.albumDeletion?.takeIf { it.busy && it.albumId == albumId } ?: return@update state
                        state.copy(albumDeletion = found?.let { asked.copy(preview = it, busy = false, looking = false) })
                    }
                }
            }
        }
    }

    private suspend fun songsOfAlbum(core: CoreClient, albumId: String): List<String> =
        withContext(ioDispatcher) { runCatching { core.listTracksByAlbum(albumId).map { it.id } }.getOrDefault(emptyList()) }

    /** Brings the library up to date and lists what the album still has. Null once it is gone. */
    private suspend fun songsLeftAfterDeletion(albumId: String): List<String>? {
        val core = coreClientProvider() ?: return emptyList()
        val isThere = withContext(ioDispatcher) {
            runCatching { SoulbeetWorkScheduler.syncLibrary(appContext, core) }
            runCatching { core.getAlbum(albumId) != null }.getOrDefault(true)
        }
        refreshLibrarySnapshot()
        return if (isThere) songsOfAlbum(core, albumId) else null
    }

    internal fun purgeAlbumDeletionFromQueue(
        deletedSongIds: List<String>,
        protectedSongIds: Set<String>,
    ) {
        for (songId in deletedSongIds + protectedSongIds) mediaRepository.songIsGone(songId)
        val currentState = _uiState.value
        if (currentState.isRemoteControlling) {
            currentState.removalsThere(deletedSongIds).forEach(remoteCommandSender)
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
        _uiState.update { it.copy(songRemoval = null) }
        removeWithUndo(
            PendingDropAction(preview.songId, preview.trackTitle, preview.discoveryTrackId, preview.toPendingDropMode()),
        )
    }

    internal suspend fun commitDropMutation(action: PendingDropAction) {
        val account = accountOf(_uiState.value.config)
        val isDeletion = action.mode == PendingDropMode.DeleteFromLibrary
        try {
            if (isDeletion) waitingRemovals.remember(account, action)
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
            // From here the outbox keeps it, or it failed for good. The note of a deletion stays
            // until the server has answered.
            if (!isDeletion || (!enqueued && !isClosed)) waitingRemovals.forget(account, action)
            if (!enqueued) {
                bringBack(action)
                hiddenTriageIds.update { it - keysToRelease }
                decisions.cameBack()
            }
            if (enqueued && action.trackId.isNotBlank()) {
                mediaRepository.songIsGone(action.trackId)
                // It stands in the queue again when the one behind New picks came back meanwhile.
                withContext(Dispatchers.Main.immediate) { removeTrackFromQueueAction(action.trackId) }
            }
            if (enqueued &&
                (action.mode == PendingDropMode.DeleteFromLibrary ||
                    action.mode == PendingDropMode.DropDiscovery) &&
                action.trackId.isNotBlank()
            ) {
                val trackPinTarget = FfiPinTarget.Track(action.trackId)
                val activePinJob = withContext(Dispatchers.Main.immediate) {
                    pinOperationJobs.remove(trackPinTarget)
                }
                activePinJob?.cancel()
                if (activePinJob != null) {
                    withTimeoutOrNull(1_500L) {
                        runCatching { activePinJob.join() }
                    }
                }
                // OutboxMutation.Drop has deleted the song here. Once more would also take away one
                // that the server refused to delete in the meantime.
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
                    ).afterDrop(action.trackId)
                }
            }
            if (enqueued && action.leavesLists && !_uiState.value.config.offlineOnly) {
                withContext(ioDispatcher) { runCatching { core.drainOutbox() } }
                showRefusedChanges(core)
            }
            // Without this screen nobody sees its notice. The next one asks what became of the song.
            if (isDeletion && !isOnItsWay(core, action) && !isClosed) waitingRemovals.forget(account, action)
            refreshLibrarySnapshot()
            if (enqueued && keysToRelease.isNotEmpty()) {
                hiddenTriageIds.update { it - keysToRelease }
            }
        } finally {
            queueCuts.forget(action.undoKey)
            _uiState.update { it.copy(removals = it.removals - action) }
            if (action.trackId.isNotBlank()) mediaRepository.removePendingDropTrackId(action.trackId)
        }
    }

    /** Nothing was removed, so the song returns to the queue it left. */
    private fun bringBack(action: PendingDropAction) {
        if (action.trackId.isNotBlank()) mediaRepository.removePendingDropTrackId(action.trackId)
        queueCuts.restore(action.undoKey)
        notRemovedNotice(LocalizedContext.wrapSaved(appContext), listOf(action))
            ?.let { showNotice(it, isError = true) }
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
            val remote = withContext(ioDispatcher) {
                core.searchRemote(query = query, provider = provider, limit = 20u)
            }
            if (remoteSearchGen.get() != gen || !_uiState.value.searchQuery.trim().equals(query, ignoreCase = true)) {
                return
            }
            val resolvedOwned = withContext(ioDispatcher) {
                resolveOwnedRemoteTracks(core, remote.tracks, _uiState.value.searchResults?.localTracks.orEmpty())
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
                    ownedRemoteTrackIds = state.ownedRemoteTrackIds + resolvedOwned,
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
                                error = "Still connecting to your library. Try again in a moment.",
                            ),
                        )
                    }
                }
                return@launch
            }
            try {
                val detail: FfiRemoteAlbumDetail = withContext(ioDispatcher) {
                    core.getRemoteAlbum(album.id)
                }
                if (remoteAlbumGen.get() != gen) return@launch
                val ownedTracks = withContext(ioDispatcher) {
                    resolveOwnedRemoteAlbumTracks(core, detail.album, detail.tracks, _uiState.value.albums)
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
                        ownedRemoteTrackIds = state.ownedRemoteTrackIds + ownedTracks,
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
        val returnArtist = _uiState.value.remoteAlbumDetail?.returnToArtist
        val currentArtistSheet = _uiState.value.remoteArtistDetail
        _uiState.update { it.copy(remoteAlbumDetail = null) }
        if (returnArtist != null && currentArtistSheet == null) {
            openRemoteArtist(returnArtist)
        }
    }

    fun searchArtistByName(artistName: String) {
        val trimmed = artistName.trim()
        if (trimmed.isEmpty()) return
        remoteAlbumJob?.cancel()
        remoteAlbumGen.incrementAndGet()
        remoteArtistJob?.cancel()
        remoteArtistGen.incrementAndGet()
        _uiState.update {
            it.copy(
                remoteAlbumDetail = null,
                remoteArtistDetail = null,
                selectedTab = AppTab.SEARCH,
                searchFilter = SearchFilter.ARTISTS,
            )
        }
        onSearchQueryChanged(trimmed)
        submitSearch()
    }

    fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            val msg = "Connect online to download albums"
            _uiState.update { state ->
                val current = state.remoteAlbumDetail ?: return@update state
                if (current.album.id != album.id) return@update state
                state.copy(
                    remoteAlbumDetail = current.copy(
                        isDownloading = false,
                        downloadMessage = msg,
                        downloadIsError = true,
                    ),
                )
            }
            showNotice(msg, isError = true)
            return
        }
        val key = albumDownloadKey(album)
        when (val existing = _uiState.value.effectiveAlbumDownloadState(album)) {
            is AlbumDownloadState.InFlight -> return
            is AlbumDownloadState.NeedsManualChoice -> {
                openDownloadOptions(key, existing)
                return
            }
            is AlbumDownloadState.InLibrary -> {
                val localAlbum = existing.albumId?.let { id ->
                    _uiState.value.albums.firstOrNull { it.id == id }
                } ?: findMatchingLocalAlbum(_uiState.value.albums, album.artist, album.title)
                if (localAlbum != null) {
                    closeRemoteAlbum()
                    openAlbumDetail(localAlbum)
                    return
                }
            }
            is AlbumDownloadState.NeedsAttention, is AlbumDownloadState.Imported -> {
                setShowTransfersSheet(true)
                return
            }
            is AlbumDownloadState.Failed, null -> Unit
        }

        val core = coreClientProvider()
        if (core == null) {
            val errMsg = "Still connecting to your library. Try again in a moment."
            _uiState.update { state ->
                state.copy(
                    albumDownloadStates = state.albumDownloadStates + (key to AlbumDownloadState.Failed(errMsg)),
                    remoteAlbumDetail = state.remoteAlbumDetail?.takeIf { it.album.id == album.id }?.copy(
                        isDownloading = false,
                        downloadMessage = errMsg,
                        downloadIsError = true,
                    ) ?: state.remoteAlbumDetail,
                )
            }
            showNotice(errMsg, isError = true)
            return
        }
        if (_uiState.value.transferSnapshot?.connected != true) {
            connectController.connectWsIfOnline(core, cfg, force = false)
        }

        val optimistic = AlbumDownloadState.InFlight(
            stageLabel = "Starting…",
            batchId = null,
            progress = null,
            albumTitle = album.title,
            artist = album.artist,
            albumId = album.id,
        )
        _uiState.update { state ->
            state.copy(
                albumDownloadStates = state.albumDownloadStates + (key to optimistic),
                remoteAlbumDetail = state.remoteAlbumDetail?.takeIf { it.album.id == album.id }?.copy(
                    isDownloading = true,
                    downloadMessage = null,
                    downloadIsError = false,
                ) ?: state.remoteAlbumDetail,
            )
        }

        val mySessionGen = sessionGen.get()
        albumDownloadJobs[key]?.cancel()
        albumDownloadJobs[key] = viewModelScope.launch {
            try {
                val batchId = withContext(ioDispatcher) {
                    core.downloadRemoteAlbum(album)
                }
                if (sessionGen.get() != mySessionGen) return@launch
                val displayMsg = formatDownloadAlbumQueuedMessage(album.title)
                _uiState.update { state ->
                    val currentState = state.albumDownloadStates[key]
                    val nextAlbumState = if (currentState is AlbumDownloadState.InFlight) {
                        currentState.copy(
                            batchId = batchId.ifBlank { currentState.batchId },
                            stageLabel = if (currentState.stageLabel == "Starting…") {
                                "Searching…"
                            } else {
                                currentState.stageLabel
                            },
                        )
                    } else {
                        currentState ?: optimistic.copy(
                            batchId = batchId.ifBlank { null },
                            stageLabel = "Searching…",
                        )
                    }
                    state.copy(
                        albumDownloadStates = state.albumDownloadStates + (key to nextAlbumState),
                        remoteAlbumDetail = state.remoteAlbumDetail?.takeIf { it.album.id == album.id }?.copy(
                            isDownloading = false,
                            downloadMessage = displayMsg,
                            downloadIsError = false,
                        ) ?: state.remoteAlbumDetail,
                    )
                }
                if (batchId.isNotBlank()) {
                    replayBufferedAutoDownloadEvents(batchId)
                }
                val afterReplay = _uiState.value.albumDownloadStates[key]
                if (afterReplay is AlbumDownloadState.InFlight) {
                    showNotice(displayMsg)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (sessionGen.get() != mySessionGen) return@launch
                val errMsg = friendlyAcquireFailureMessage(e.localizedMessage ?: "Couldn't start album download")
                _uiState.update { state ->
                    state.copy(
                        albumDownloadStates = state.albumDownloadStates + (key to AlbumDownloadState.Failed(errMsg)),
                        remoteAlbumDetail = state.remoteAlbumDetail?.takeIf { it.album.id == album.id }?.copy(
                            isDownloading = false,
                            downloadMessage = errMsg,
                            downloadIsError = true,
                        ) ?: state.remoteAlbumDetail,
                    )
                }
                showNotice(errMsg, isError = true)
            } finally {
                albumDownloadJobs.remove(key)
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
            val core = coreClientProvider()
            if (core == null) {
                if (remoteArtistGen.get() == gen) {
                    _uiState.update { state ->
                        state.copy(
                            remoteArtistDetail = state.remoteArtistDetail?.copy(
                                isLoading = false,
                                error = "Still connecting to your library. Try again in a moment.",
                            ),
                        )
                    }
                }
                return@launch
            }
            try {
                val detail = withContext(ioDispatcher) {
                    core.getRemoteArtist(artistId = artist.id, name = artist.name)
                }
                if (remoteArtistGen.get() != gen) return@launch
                val ownedTracks = if (detail != null && detail.topTracks.isNotEmpty()) {
                    withContext(ioDispatcher) {
                        resolveOwnedRemoteTracks(core, detail.topTracks, emptyList())
                    }
                } else {
                    emptyMap()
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
                            ownedRemoteTrackIds = state.ownedRemoteTrackIds + ownedTracks,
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
            showNotice("Connect online to get tracks", isError = true)
            return
        }
        val key = acquireTrackKey(match)
        when (val existing = _uiState.value.effectiveTrackAcquireState(match)) {
            is TrackAcquireState.InFlight -> return
            is TrackAcquireState.InLibrary -> {
                viewModelScope.launch {
                    playAcquiredSongById(existing.songId, match.title)
                }
                return
            }
            is TrackAcquireState.NeedsManualChoice -> {
                openDownloadOptions(key, existing)
                return
            }
            is TrackAcquireState.NeedsAttention, TrackAcquireState.Imported -> {
                setShowTransfersSheet(true)
                return
            }
            is TrackAcquireState.Failed, null -> Unit
        }

        val core = coreClientProvider()
        if (core != null && _uiState.value.transferSnapshot?.connected != true) {
            connectController.connectWsIfOnline(core, cfg, force = false)
        }

        val albumName = match.album.trim().takeIf { it.isNotEmpty() }
        val mbid = match.mbid.trim().takeIf { it.isNotEmpty() }
        val durationSecs = match.durationSecs.toLong().takeIf { it > 0L }
        val optimistic = TrackAcquireState.InFlight(
            stageLabel = "Acquiring…",
            artist = match.artist,
            title = match.title,
            album = albumName,
            recordingMbid = mbid,
            durationSecs = durationSecs,
        )
        _uiState.update {
            it.copy(trackAcquireStates = it.trackAcquireStates + (key to optimistic))
        }

        val mySessionGen = sessionGen.get()
        acquireRequestJobs[key]?.cancel()
        acquireRequestJobs[key] = viewModelScope.launch {
            try {
                val outcome = apiClient.acquireAndPlay(
                    config = cfg,
                    artist = match.artist,
                    title = match.title,
                    album = albumName,
                    recordingMbid = mbid,
                    durationSecs = durationSecs,
                )
                if (sessionGen.get() != mySessionGen) return@launch
                when (outcome) {
                    is AcquireAndPlayOutcome.AlreadyOwned -> {
                        val synced = withContext(ioDispatcher) {
                            runCatching { coreClientProvider()?.syncSongById(outcome.songId) }.getOrNull()
                        }
                        if (sessionGen.get() != mySessionGen) return@launch
                        _uiState.update { state ->
                            state.copy(
                                trackAcquireStates = state.trackAcquireStates +
                                    (key to TrackAcquireState.InLibrary(outcome.songId)),
                                ownedRemoteTrackIds = state.ownedRemoteTrackIds + (key to outcome.songId),
                            )
                        }
                        playAcquiredSongById(
                            songId = outcome.songId,
                            fallbackTitle = match.title,
                            prefetchedTrack = synced,
                        )
                    }

                    is AcquireAndPlayOutcome.Started -> {
                        val reqId = outcome.requestId.trim()
                        if (reqId.isNotEmpty()) {
                            localAcquireRequestIds.add(reqId)
                        }
                        _uiState.update { state ->
                            val current = state.trackAcquireStates[key]
                            if (current is TrackAcquireState.InFlight) {
                                state.copy(
                                    trackAcquireStates = state.trackAcquireStates + (
                                        key to current.copy(
                                            requestId = reqId.ifBlank { current.requestId },
                                            batchId = outcome.batchId ?: current.batchId,
                                            jobId = outcome.jobId ?: current.jobId,
                                        )
                                        ),
                                )
                            } else {
                                state
                            }
                        }
                        showNotice("Getting \"${match.title}\"…")
                    }

                    is AcquireAndPlayOutcome.Failed -> {
                        val friendly = friendlyAcquireFailureMessage(outcome.message)
                        _uiState.update {
                            it.copy(
                                trackAcquireStates = it.trackAcquireStates +
                                    (key to TrackAcquireState.Failed(friendly)),
                            )
                        }
                        showNotice(friendly, isError = true)
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (sessionGen.get() != mySessionGen) return@launch
                val friendly = friendlyAcquireFailureMessage(e.localizedMessage ?: "Couldn't get track right now")
                _uiState.update {
                    it.copy(
                        trackAcquireStates = it.trackAcquireStates +
                            (key to TrackAcquireState.Failed(friendly)),
                    )
                }
                showNotice(friendly, isError = true)
            } finally {
                acquireRequestJobs.remove(key)
            }
        }
    }

    internal fun onAcquireAndPlayEvent(event: FfiAcquireAndPlayEvent) {
        val currentStates = _uiState.value.trackAcquireStates
        val resolved = resolveAcquireEventKey(currentStates, event)
        val key = resolved.key
        val existing = currentStates[key] as? TrackAcquireState.InFlight
        val reqId = event.requestId.trim()
        val isLocalInitiated = existing != null || (reqId.isNotEmpty() && reqId in localAcquireRequestIds)
        if (existing != null && reqId.isNotEmpty()) {
            localAcquireRequestIds.add(reqId)
        }

        val recordingMbid = event.recordingMbid?.trim()?.takeIf { it.isNotEmpty() }
            ?: existing?.recordingMbid
        val artist = event.artist.ifBlank { existing?.artist.orEmpty() }
        val title = event.title.ifBlank { existing?.title.orEmpty() }

        // Events initiated on another device must never hijack Android playback, pop up the
        // manual source picker, or show unrelated failure notices. On Ready, silently sync
        // the newly acquired track and refresh ownership.
        if (!isLocalInitiated) {
            val ready = event.stage as? FfiAcquireAndPlayStage.Ready ?: return
            val mySessionGen = sessionGen.get()
            val songId = ready.navidromeSongId?.trim()?.takeIf { it.isNotEmpty() }
            viewModelScope.launch {
                val core = coreClientProvider()
                if (songId != null) {
                    withContext(ioDispatcher) {
                        runCatching { core?.syncSongById(songId) }
                    }
                    if (sessionGen.get() != mySessionGen) return@launch
                    _uiState.update { state ->
                        state.copy(
                            ownedRemoteTrackIds = state.ownedRemoteTrackIds + (key to songId),
                        )
                    }
                    refreshLibrarySnapshot()
                } else {
                    scheduleCoreDomainSync(delayMs = 200L)
                }
            }
            return
        }

        when (val stage = event.stage) {
            is FfiAcquireAndPlayStage.Acquiring -> {
                val label = if (!stage.source.isNullOrBlank()) "Downloading…" else "Searching…"
                val updated = (existing ?: TrackAcquireState.InFlight(
                    stageLabel = label,
                    artist = artist,
                    title = title,
                    recordingMbid = recordingMbid,
                )).copy(
                    stageLabel = label,
                    requestId = reqId.ifBlank { existing?.requestId },
                    recordingMbid = recordingMbid,
                )
                _uiState.update { state ->
                    state.copy(trackAcquireStates = state.trackAcquireStates + (key to updated))
                }
            }

            FfiAcquireAndPlayStage.Importing -> {
                val updated = (existing ?: TrackAcquireState.InFlight(
                    stageLabel = "Importing…",
                    artist = artist,
                    title = title,
                    recordingMbid = recordingMbid,
                )).copy(
                    stageLabel = "Importing…",
                    requestId = reqId.ifBlank { existing?.requestId },
                    recordingMbid = recordingMbid,
                )
                _uiState.update { state ->
                    state.copy(trackAcquireStates = state.trackAcquireStates + (key to updated))
                }
            }

            FfiAcquireAndPlayStage.Indexing -> {
                val updated = (existing ?: TrackAcquireState.InFlight(
                    stageLabel = "Saving…",
                    artist = artist,
                    title = title,
                    recordingMbid = recordingMbid,
                )).copy(
                    stageLabel = "Saving…",
                    requestId = reqId.ifBlank { existing?.requestId },
                    recordingMbid = recordingMbid,
                )
                _uiState.update { state ->
                    state.copy(trackAcquireStates = state.trackAcquireStates + (key to updated))
                }
            }

            is FfiAcquireAndPlayStage.Ready -> {
                if (reqId.isNotEmpty()) {
                    localAcquireRequestIds.remove(reqId)
                }
                val mySessionGen = sessionGen.get()
                val songId = stage.navidromeSongId?.trim()?.takeIf { it.isNotEmpty() }
                viewModelScope.launch {
                    val core = coreClientProvider()
                    if (songId != null) {
                        val syncedTrack = withContext(ioDispatcher) {
                            runCatching { core?.syncSongById(songId) }.getOrNull()
                                ?: run {
                                    pushWeatherCoordinatesToCore(core, _uiState.value.config)
                                    runCatching { core?.let { SoulbeetWorkScheduler.syncLibrary(appContext, it) } }
                                    runCatching { core?.getTrack(songId) }.getOrNull()
                                }
                        }
                        if (sessionGen.get() != mySessionGen) return@launch
                        _uiState.update { state ->
                            state.copy(
                                trackAcquireStates = state.trackAcquireStates +
                                    (key to TrackAcquireState.InLibrary(songId)),
                                ownedRemoteTrackIds = state.ownedRemoteTrackIds + (key to songId),
                            )
                        }
                        if (stage.alreadyOwned) {
                            refreshLibrarySnapshot()
                        } else {
                            showNotice("Added \"$title\" to your library")
                            playAcquiredSongById(
                                songId = songId,
                                fallbackTitle = title,
                                prefetchedTrack = syncedTrack,
                                showPlayingNotice = false,
                            )
                        }
                    } else {
                        withContext(ioDispatcher) {
                            pushWeatherCoordinatesToCore(core, _uiState.value.config)
                            runCatching { core?.let { SoulbeetWorkScheduler.syncLibrary(appContext, it) } }
                        }
                        if (sessionGen.get() != mySessionGen) return@launch
                        val resolvedLocal = core?.let {
                            withContext(ioDispatcher) {
                                findLocalTrackByArtistTitle(it, artist, title)
                            }
                        }
                        _uiState.update { state ->
                            val nextMap = if (resolvedLocal != null) {
                                state.trackAcquireStates + (key to TrackAcquireState.InLibrary(resolvedLocal.id))
                            } else {
                                state.trackAcquireStates - key
                            }
                            state.copy(
                                trackAcquireStates = nextMap,
                                ownedRemoteTrackIds = if (resolvedLocal != null) {
                                    state.ownedRemoteTrackIds + (key to resolvedLocal.id)
                                } else {
                                    state.ownedRemoteTrackIds
                                },
                            )
                        }
                        refreshLibrarySnapshot()
                        showNotice("Added \"$title\" to your library")
                    }
                }
            }

            is FfiAcquireAndPlayStage.NeedsManualChoice -> {
                val choiceState = TrackAcquireState.NeedsManualChoice(
                    searchId = stage.searchId,
                    candidates = stage.results,
                    bestScore = stage.bestScore,
                    threshold = stage.threshold,
                    artist = artist,
                    title = title,
                    album = existing?.album,
                    recordingMbid = recordingMbid,
                    durationSecs = existing?.durationSecs,
                )
                _uiState.update { state ->
                    state.copy(trackAcquireStates = state.trackAcquireStates + (key to choiceState))
                }
                openDownloadOptions(key, choiceState, byItself = true)
            }

            is FfiAcquireAndPlayStage.Failed -> {
                if (reqId.isNotEmpty()) {
                    localAcquireRequestIds.remove(reqId)
                }
                if (stage.missesInLibrary) {
                    // Its file can have any name, so the phone keeps what leads to it on the list. The list
                    // itself can have said it first.
                    val download = existing ?: (currentStates[key] as? TrackAcquireState.NeedsAttention)?.download
                    val missed = download?.let { mapOf(key to TrackAcquireState.NeedsAttention(it)) }.orEmpty()
                    _uiState.update { it.copy(trackAcquireStates = it.trackAcquireStates - key + missed) }
                    return
                }
                val friendly = friendlyAcquireFailureMessage(stage.message)
                _uiState.update { state ->
                    state.copy(
                        trackAcquireStates = state.trackAcquireStates +
                            (key to TrackAcquireState.Failed(friendly)),
                    )
                }
                showNotice(friendly, isError = true)
            }
        }
    }

    internal fun onAutoDownloadEvent(
        event: FfiAutoDownloadEvent,
        nowMs: Long = System.currentTimeMillis(),
    ) {
        val batchId = autoDownloadEventBatchId(event)
        if (batchId.isBlank()) return
        pruneExpiredAutoDownloadBuffers(nowMs)
        val currentMap = _uiState.value.albumDownloadStates
        val entry = findAlbumDownloadByBatchId(currentMap, batchId)
        if (entry == null) {
            val queue = pendingAutoDownloadEvents.computeIfAbsent(batchId) { mutableListOf() }
            synchronized(queue) {
                if (queue.size >= MAX_BUFFERED_AUTO_DOWNLOAD_EVENTS) {
                    queue.removeAt(0)
                }
                queue.add(BufferedAutoDownloadEvent(event = event, receivedAtMs = nowMs))
            }
            return
        }
        val (key, existing) = entry
        val inFlight = existing as? AlbumDownloadState.InFlight

        when (event) {
            is FfiAutoDownloadEvent.Searching -> {
                if (inFlight != null) {
                    _uiState.update { st ->
                        st.copy(albumDownloadStates = st.albumDownloadStates + (key to inFlight.copy(stageLabel = "Searching…")))
                    }
                }
            }

            is FfiAutoDownloadEvent.ScoringResults -> {
                if (inFlight != null) {
                    _uiState.update { st ->
                        st.copy(albumDownloadStates = st.albumDownloadStates + (key to inFlight.copy(stageLabel = "Matching sources…")))
                    }
                }
            }

            is FfiAutoDownloadEvent.PickedSource -> {
                if (inFlight != null) {
                    _uiState.update { st ->
                        st.copy(albumDownloadStates = st.albumDownloadStates + (key to inFlight.copy(stageLabel = "Starting download…")))
                    }
                }
            }

            is FfiAutoDownloadEvent.Downloading -> {
                if (inFlight != null) {
                    _uiState.update { st ->
                        st.copy(albumDownloadStates = st.albumDownloadStates + (key to inFlight.copy(stageLabel = "Downloading…")))
                    }
                }
            }

            is FfiAutoDownloadEvent.FallbackToManual -> {
                val albumTitle = inFlight?.albumTitle ?: _uiState.value.remoteAlbumDetail?.album?.title.orEmpty()
                val artist = inFlight?.artist ?: _uiState.value.remoteAlbumDetail?.album?.artist.orEmpty()
                val albumId = inFlight?.albumId ?: _uiState.value.remoteAlbumDetail?.album?.id.orEmpty()
                val manual = AlbumDownloadState.NeedsManualChoice(
                    batchId = event.batchId,
                    searchId = event.searchId,
                    candidates = event.results,
                    reason = event.reason,
                    albumTitle = albumTitle,
                    artist = artist,
                    albumId = albumId,
                )
                _uiState.update { st ->
                    st.copy(albumDownloadStates = st.albumDownloadStates + (key to manual))
                }
                openDownloadOptions(key, manual, byItself = true)
            }

            is FfiAutoDownloadEvent.Failed -> {
                val friendly = friendlyAcquireFailureMessage(event.message)
                _uiState.update { st ->
                    st.copy(
                        albumDownloadStates = st.albumDownloadStates + (key to AlbumDownloadState.Failed(friendly)),
                        remoteAlbumDetail = st.remoteAlbumDetail?.takeIf { albumDownloadKey(it.album) == key }?.copy(
                            isDownloading = false,
                            downloadMessage = friendly,
                            downloadIsError = true,
                        ) ?: st.remoteAlbumDetail,
                    )
                }
                showNotice(friendly, isError = true)
            }
        }
    }

    internal fun replayBufferedAutoDownloadEvents(
        batchId: String,
        nowMs: Long = System.currentTimeMillis(),
    ) {
        if (batchId.isBlank()) return
        val buffered = pendingAutoDownloadEvents.remove(batchId) ?: return
        val snapshot = synchronized(buffered) { buffered.toList() }
        for (item in snapshot) {
            if (nowMs - item.receivedAtMs <= AUTO_DOWNLOAD_BUFFER_TTL_MS) {
                onAutoDownloadEvent(item.event, nowMs = nowMs)
            }
        }
    }

    private fun pruneExpiredAutoDownloadBuffers(nowMs: Long) {
        val it = pendingAutoDownloadEvents.entries.iterator()
        while (it.hasNext()) {
            val entry = it.next()
            val emptyAfterPrune = synchronized(entry.value) {
                entry.value.removeAll { nowMs - it.receivedAtMs > AUTO_DOWNLOAD_BUFFER_TTL_MS }
                entry.value.isEmpty()
            }
            if (emptyAfterPrune) {
                it.remove()
            }
        }
    }

    /** What the list says of the songs it has, by the one rule all apps share. */
    private suspend fun askTransfersList(songs: List<FfiOnlineTrackMatch>): Map<String, FfiTransferState> {
        val states = coreClientProvider()?.let {
            withContext(ioDispatcher) { runCatching { it.listedSongs(songs) }.getOrNull() }
        }.orEmpty()
        return songs.zip(states).mapNotNull { (song, state) -> state?.let { acquireTrackKey(song) to it } }.toMap()
    }

    private suspend fun findOnTransfersList(
        songs: List<FfiOnlineTrackMatch>,
        detail: RemoteAlbumDetailUi?,
    ) {
        val core = coreClientProvider().takeUnless { songs.isEmpty() && detail == null }
        val listed = if (core == null) emptyMap() else askTransfersList(songs)
        val isMissed = core != null && detail != null && withContext(ioDispatcher) {
            runCatching { core.missesSongsOf(detail.album, detail.tracks) }.getOrDefault(false)
        }
        val missedAlbum = detail?.takeIf { isMissed }?.let { albumDownloadKey(it.album) }
        _uiState.update { it.copy(listedSongs = listed, missedAlbum = missedAlbum) }
    }

    internal fun reconcileAcquisitionsFromTransferSnapshot(
        snapshot: FfiTransferSnapshot,
        nowMs: Long = System.currentTimeMillis(),
    ) {
        val state = _uiState.value
        val trackStates = state.trackAcquireStates
        val albumStates = state.albumDownloadStates
        if (trackStates.isEmpty() && albumStates.isEmpty()) return

        var tracksChanged = false
        var albumsChanged = false
        var shouldSyncLibrary = false
        val nextTracks = trackStates.toMutableMap()
        val nextAlbums = albumStates.toMutableMap()

        for ((key, current) in trackStates) {
            val value = when (current) {
                is TrackAcquireState.InFlight -> current
                is TrackAcquireState.NeedsAttention -> current.download ?: continue
                else -> continue
            }
            val batchId = value.batchId?.takeIf { it.isNotBlank() }
            val jobId = value.jobId?.takeIf { it.isNotBlank() }
            val trackedKeys = value.trackedTransferKeys
            val matchedItems = snapshot.itemsOf(value)
            if (matchedItems.isEmpty()) {
                if (current is TrackAcquireState.NeedsAttention) continue
                if (snapshot.connected) {
                    val elapsedMs = nowMs - value.startedAtMs
                    val hasServerKey = batchId != null || jobId != null || trackedKeys.isNotEmpty()
                    val isPastSearchStage = trackedKeys.isNotEmpty() ||
                        value.stageLabel.startsWith("Downloading") ||
                        value.stageLabel.endsWith("%") ||
                        value.stageLabel == "Importing…" ||
                        value.stageLabel == "Saving…"
                    val isOrphaned = (hasServerKey && isPastSearchStage && elapsedMs >= ORPHAN_ACTIVE_TRANSFER_TIMEOUT_MS) ||
                        elapsedMs >= ORPHAN_INFLIGHT_MAX_TIMEOUT_MS
                    if (isOrphaned) {
                        val ownedId = state.ownedRemoteTrackIds[key]
                        if (!ownedId.isNullOrBlank()) {
                            nextTracks[key] = TrackAcquireState.InLibrary(ownedId)
                        } else {
                            nextTracks.remove(key)
                            shouldSyncLibrary = true
                        }
                        tracksChanged = true
                    }
                }
                continue
            }

            val allInLibrary = matchedItems.all { it.isImported }
            val anyActive = matchedItems.any { it.isActive }
            val anyOrganizing = matchedItems.any { it.isOnItsWayIn }
            val allCancelled = matchedItems.all { it.state == FfiTransferState.CANCELLED }
            val anyWaits = matchedItems.any { snapshot.waitsForListener(it) }
            val anyFailed = matchedItems.any { it.state == FfiTransferState.FAILED }
            fun show(stageLabel: String) {
                val next = value.copy(stageLabel = stageLabel)
                if (current != next) {
                    nextTracks[key] = next
                    tracksChanged = true
                }
            }

            when {
                allInLibrary -> {
                    show("Saving…")
                    shouldSyncLibrary = true
                }
                !anyActive && allCancelled -> {
                    nextTracks.remove(key)
                    tracksChanged = true
                }
                !anyActive && anyWaits -> {
                    if (current !is TrackAcquireState.NeedsAttention) {
                        nextTracks[key] = TrackAcquireState.NeedsAttention(value)
                        tracksChanged = true
                    }
                }
                !anyActive && anyFailed -> {
                    val err = matchedItems.firstOrNull { !it.error.isNullOrBlank() }?.error
                        ?: "Download couldn't complete"
                    nextTracks[key] = TrackAcquireState.Failed(friendlyAcquireFailureMessage(err))
                    tracksChanged = true
                }
                anyOrganizing -> show("Importing…")
                anyActive -> {
                    val maxProg = matchedItems.maxOfOrNull { it.progress } ?: 0.0
                    val pct = maxProg.roundToInt().coerceIn(0, 100)
                    show(if (pct in 1..99) "$pct%" else "Downloading…")
                }
            }
        }

        for ((key, current) in albumStates) {
            val value = when (current) {
                is AlbumDownloadState.InFlight -> current
                is AlbumDownloadState.NeedsAttention -> current.download ?: continue
                is AlbumDownloadState.Imported -> current.download
                else -> continue
            }
            val batchId = value.batchId?.takeIf { it.isNotBlank() }
            val trackedKeys = value.trackedTransferKeys
            val group = snapshot.groupOf(value)
            val matchedItems = group?.items ?: if (trackedKeys.isNotEmpty()) {
                snapshot.items.filter { it.id in trackedKeys || it.item in trackedKeys }
            } else {
                emptyList()
            }
            if (group == null && matchedItems.isEmpty()) {
                if (current !is AlbumDownloadState.InFlight) continue
                if (snapshot.connected) {
                    val elapsedMs = nowMs - value.startedAtMs
                    val hasServerKey = batchId != null || trackedKeys.isNotEmpty()
                    val isPastSearchStage = trackedKeys.isNotEmpty() ||
                        value.stageLabel.startsWith("Downloading") ||
                        value.stageLabel == "Importing…"
                    val isOrphaned = (hasServerKey && isPastSearchStage && elapsedMs >= ORPHAN_ACTIVE_TRANSFER_TIMEOUT_MS) ||
                        elapsedMs >= ORPHAN_INFLIGHT_MAX_TIMEOUT_MS
                    if (isOrphaned) {
                        val localMatch = findMatchingLocalAlbum(state.albums, value.artist, value.albumTitle)
                        if (localMatch != null) {
                            nextAlbums[key] = AlbumDownloadState.InLibrary(albumId = localMatch.id)
                        } else {
                            nextAlbums.remove(key)
                            shouldSyncLibrary = true
                        }
                        albumsChanged = true
                    }
                }
                continue
            }

            val anyOrganizing = matchedItems.any { it.isOnItsWayIn }
            val anyActive = (group?.activeCount ?: 0u) > 0u || matchedItems.any { it.isActive }
            val completedCount = group?.completedCount?.toInt()
                ?: matchedItems.count { it.isImported }
            val anyWaits = matchedItems.any { snapshot.waitsForListener(it) }
            val allCancelled = matchedItems.isNotEmpty() && matchedItems.all { it.state == FfiTransferState.CANCELLED }
            val anyFailed = matchedItems.any { it.state == FfiTransferState.FAILED }
            val allInLibrary = !anyActive &&
                completedCount > 0 &&
                !anyWaits &&
                !anyFailed &&
                !allCancelled

            when {
                allInLibrary && matchedItems.any { it.state == FfiTransferState.IMPORTED } -> {
                    if (current !is AlbumDownloadState.Imported) {
                        nextAlbums[key] = AlbumDownloadState.Imported(value)
                        albumsChanged = true
                        shouldSyncLibrary = true
                    }
                }
                allInLibrary -> {
                    val localMatch = findMatchingLocalAlbum(state.albums, value.artist, value.albumTitle)
                    nextAlbums[key] = AlbumDownloadState.InLibrary(albumId = localMatch?.id)
                    albumsChanged = true
                    shouldSyncLibrary = true
                }
                !anyActive && allCancelled -> {
                    nextAlbums.remove(key)
                    albumsChanged = true
                }
                !anyActive && anyWaits -> {
                    if (current !is AlbumDownloadState.NeedsAttention) {
                        nextAlbums[key] = AlbumDownloadState.NeedsAttention(value)
                        albumsChanged = true
                    }
                }
                !anyActive && anyFailed -> {
                    val err = matchedItems.firstOrNull { !it.error.isNullOrBlank() }?.error
                        ?: "Album download couldn't complete"
                    nextAlbums[key] = AlbumDownloadState.Failed(friendlyAcquireFailureMessage(err))
                    albumsChanged = true
                }
                anyActive -> {
                    val rawProgress = group?.percent?.toDouble()
                        ?: matchedItems.map { it.progress }.average().takeIf { !it.isNaN() }
                        ?: 0.0
                    val pct = rawProgress.roundToInt().coerceIn(0, 100)
                    val nextLabel = when {
                        anyOrganizing -> "Importing…"
                        pct in 1..99 -> "Downloading $pct%"
                        else -> "Downloading…"
                    }
                    val next = value.copy(stageLabel = nextLabel, progress = rawProgress)
                    if (current != next) {
                        nextAlbums[key] = next
                        albumsChanged = true
                    }
                }
            }
        }

        if (tracksChanged || albumsChanged) {
            _uiState.update { st ->
                st.copy(
                    trackAcquireStates = if (tracksChanged) nextTracks else st.trackAcquireStates,
                    albumDownloadStates = if (albumsChanged) nextAlbums else st.albumDownloadStates,
                )
            }
        }
        if (shouldSyncLibrary) {
            scheduleCoreDomainSync(delayMs = 200L)
        }
    }

    /** Lets the listener choose where [album] comes from. */
    fun openDownloadOptions(album: FfiOnlineAlbumMatch) {
        openDownloadOptions(
            SourcePickFor(albumDownloadKey(album), FfiPickTarget.Album(album.id, album.title, album.artist)),
        )
    }

    private fun openDownloadOptions(
        key: String,
        state: AlbumDownloadState.NeedsManualChoice,
        byItself: Boolean = false,
    ) = openDownloadOptions(
        SourcePickFor(
            key = key,
            target = FfiPickTarget.Album(state.albumId, state.albumTitle, state.artist),
            reason = state.reason,
            searchId = state.searchId,
            earlier = state.candidates,
        ),
        byItself,
    )

    private fun openDownloadOptions(
        key: String,
        state: TrackAcquireState.NeedsManualChoice,
        byItself: Boolean = false,
    ) = openDownloadOptions(
        SourcePickFor(
            key = key,
            target = FfiPickTarget.Song(
                title = state.title,
                artist = state.artist,
                album = state.album,
                recordingMbid = state.recordingMbid,
                seconds = state.durationSecs?.takeIf { it > 0L }?.toUInt(),
            ),
            reason = FfiManualReason.NoConfidentMatch,
            searchId = state.searchId,
            earlier = state.candidates,
        ),
        byItself,
    )

    internal fun openDownloadOptions(of: SourcePickFor, byItself: Boolean = false) {
        val cfg = _uiState.value.config
        val core = coreClientProvider()
        when {
            cfg.offlineOnly || !cfg.isConfigured -> showNotice("Connect online to download", isError = true)
            core == null -> showNotice("Still connecting to your library. Try again in a moment.", isError = true)
            else -> {
                if (_uiState.value.transferSnapshot?.connected != true) {
                    connectController.connectWsIfOnline(core, cfg, force = false)
                }
                sourcePicks.open(core, of, byItself)
            }
        }
    }

    private suspend fun playAcquiredSongById(
        songId: String,
        fallbackTitle: String,
        prefetchedTrack: FfiTrack? = null,
        showPlayingNotice: Boolean = true,
    ) {
        val core = coreClientProvider()
        val track = prefetchedTrack ?: withContext(ioDispatcher) {
            core?.getTrack(songId) ?: run {
                runCatching { core?.syncSongById(songId) }.getOrNull()
            } ?: run {
                pushWeatherCoordinatesToCore(core, _uiState.value.config)
                runCatching { core?.let { SoulbeetWorkScheduler.syncLibrary(appContext, it) } }
                core?.getTrack(songId)
            }
        }
        refreshLibrarySnapshot()
        if (track != null) {
            playTrack(track, sourceLabel = "Library")
            if (showPlayingNotice && !_uiState.value.isRemoteControlling) {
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
        _uiState.update { it.copy(libraryCategory = category) }
        if (category == LibraryCategory.TRACKS) libraryTracks.open()
        if (category == LibraryCategory.STATS) loadLibraryInsights()
    }

    fun loadLibraryInsights() {
        val core = coreClientProvider() ?: return
        insightsJob?.cancel()
        insightsJob = viewModelScope.launch {
            val read = withContext(ioDispatcher) { runCatching { core.libraryInsights() } }
            if (coreClientProvider() !== core) return@launch
            _uiState.update {
                it.copy(
                    libraryInsights = read.getOrNull() ?: it.libraryInsights,
                    libraryInsightsFailed = read.isFailure,
                )
            }
        }
    }

    /** Plays the Tracks list from one of its songs on. */
    fun playLibraryTrack(trackId: String) {
        val state = _uiState.value
        if (!state.libraryTracksSettled) return
        val tracks = state.staying(state.libraryTracks)
        val index = tracks.indexOfFirst { it.id == trackId }
        val label = LocalizedContext.wrapSaved(appContext).getString(R.string.android_library_cat_tracks)
        if (index >= 0) playQueue(tracks, startIndex = index, sourceLabel = label)
    }

    private fun playLibraryTracks(collected: List<FfiTrack>, queue: LibraryTracksQueue, cutShort: Boolean) {
        val tracks = _uiState.value.staying(collected)
        if (tracks.isEmpty()) return
        val context = LocalizedContext.wrapSaved(appContext)
        if (cutShort) {
            val count = NumberFormat.getIntegerInstance(context.resources.configuration.locales[0]).format(tracks.size)
            showNotice(context.resources.getQuantityString(R.plurals.library_queue_cut_short, tracks.size, count))
        }
        val shuffle = queue == LibraryTracksQueue.SHUFFLE
        playQueue(
            tracks = tracks,
            startIndex = if (shuffle) tracks.indices.random() else 0,
            sourceLabel = context.getString(R.string.android_library_cat_tracks),
            shuffle = if (shuffle) true else null,
        )
    }

    /** Plays the favorites from one of them on. */
    fun playStarredTrack(trackId: String, sourceLabel: String) {
        val tracks = _uiState.value.run { staying(starredTracks) }
        val index = tracks.indexOfFirst { it.id == trackId }
        if (index >= 0) playQueue(tracks, startIndex = index, sourceLabel = sourceLabel)
    }

    fun playAllStarredTracks(sourceLabel: String) {
        val tracks = _uiState.value.run { staying(starredTracks) }
        if (tracks.isEmpty()) return
        playQueue(tracks = tracks, startIndex = 0, sourceLabel = sourceLabel, shuffle = false)
    }

    fun playShuffledStarredTracks(sourceLabel: String) {
        val state = _uiState.value
        val tracks = state.staying(state.starredTracks)
        if (tracks.isEmpty()) return
        val startIndex = if (state.config.offlineOnly && !state.isRemoteControlling) {
            tracks.indices.filter { tracks[it].id in state.offlineTrackIds }.randomOrNull() ?: 0
        } else {
            tracks.indices.random()
        }
        playQueue(
            tracks = tracks,
            startIndex = startIndex,
            sourceLabel = sourceLabel,
            shuffle = true,
        )
    }

    fun isPinned(target: FfiPinTarget): Boolean =
        _uiState.value.pinnedTargets.any { it.target == target }

    /** Keeps a collection offline, goes on with it, stops its download or gives it up. */
    fun togglePin(target: FfiPinTarget, label: String) {
        val state = _uiState.value
        val phase = state.pinningTargets[target]?.phase
        when {
            target in state.unpinningTargets || phase == PinDownloadPhase.INCOMPLETE -> keepOffline(target, label)
            phase != null -> stopDownload(target, label)
            state.pinnedTargets.any { it.target == target } -> removeOfflineCopy(target, label)
            else -> keepOffline(target, label)
        }
    }

    /** The songs that are here stay. Only a first download is given up as a whole. */
    private fun stopDownload(target: FfiPinTarget, label: String) {
        val core = coreClientProvider() ?: return
        val priorJob = pinOperationJobs[target]
        priorJob?.cancel()
        lateinit var stopJob: Job
        stopJob = viewModelScope.launch(start = CoroutineStart.LAZY) {
            priorJob?.let { withTimeoutOrNull(1_500L) { it.join() } }
            val stopped = withContext(ioDispatcher) { runCatching { ManualPinDownloads.stop(core, target) } }
            if (pinOperationJobs[target] !== stopJob) return@launch
            if (stopped.getOrDefault(true)) {
                pinOperationJobs.remove(target)
                refreshLibrarySnapshot()
            } else {
                showOfflineCopy(target, leaving = true)
                if (giveUpOfflineCopy(core, target, label)) {
                    showOfflineNotice(R.string.library_offline_removed_toast, label)
                }
            }
        }
        pinOperationJobs[target] = stopJob
        stopJob.start()
    }

    /** Can be taken back until the notice is gone. Until then nothing of the copy is given up. */
    fun removeOfflineCopy(target: FfiPinTarget, label: String) {
        val core = coreClientProvider() ?: return
        pinOperationJobs.remove(target)?.cancel()
        showOfflineCopy(target, leaving = true)
        undoHost.offer(
            UndoOffer(
                key = offlineUndoKey(target),
                message = UndoMessage.Text(R.string.library_offline_removed_toast, label),
                group = UNDO_OFFLINE,
                onUndo = {
                    showOfflineCopy(target, leaving = false)
                    viewModelScope.launch { refreshLibrarySnapshot() }
                },
                onCommit = { giveUpOfflineCopy(core, target, label) },
            ),
        )
    }

    private fun offlineUndoKey(target: FfiPinTarget) = "$UNDO_OFFLINE:$target"

    private fun showOfflineCopy(target: FfiPinTarget, leaving: Boolean) = _uiState.update { state ->
        val others = state.pinnedTargets.filterNot { it.target == target }
        val now = System.currentTimeMillis() / 1000L
        val container = state.selectedContainer?.takeIf { it.pinTarget == target }?.copy(isPinned = !leaving)
        val progress = ManualPinDownloads.progress.value[target].takeUnless { leaving }
        state.copy(
            pinnedTargets = if (leaving) others else others + FfiPinState(target, now),
            pinningTargets = state.pinningTargets - target + listOfNotNull(progress?.let { target to it }),
            unpinningTargets = if (leaving) state.unpinningTargets + target else state.unpinningTargets - target,
            selectedContainer = container ?: state.selectedContainer,
        )
    }

    private suspend fun giveUpOfflineCopy(core: CoreClient, target: FfiPinTarget, label: String): Boolean {
        val job = currentCoroutineContext().job
        pinOperationJobs[target] = job
        pinLabels.remove(target)
        return try {
            withContext(ioDispatcher) { core.unpin(target) }
            ManualPinDownloads.forget(target)
            resumePausedDownloads(core)
            true
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            showOfflineNotice(R.string.library_offline_remove_failed_toast, label, isError = true)
            false
        } finally {
            if (pinOperationJobs.remove(target, job)) {
                _uiState.update { it.copy(unpinningTargets = it.unpinningTargets - target) }
                if (job.isActive) refreshLibrarySnapshot()
            }
        }
    }

    private fun showOfflineNotice(text: Int, label: String, isError: Boolean = false) =
        showNotice(LocalizedContext.wrapSaved(appContext).getString(text, label), isError)

    /** Also goes on with a download that ended before it had every song. */
    fun keepOffline(target: FfiPinTarget, label: String) {
        val core = coreClientProvider() ?: return
        if (undoHost.undo(offlineUndoKey(target))) return
        undoHost.withdraw(offlineUndoKey(target))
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
                val missing = pinResult.getOrElse {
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
                    showOfflineNotice(R.string.library_offline_keep_failed_toast, label, isError = true)
                    return@launch
                }

                if (missing.isEmpty()) {
                    ManualPinDownloads.forget(target)
                    showOfflineNotice(R.string.library_offline_ready_toast, label)
                    return@launch
                }

                pinLabels[target] = label
                ManualPinDownloads.queue(target, missing.size)
                if (core.isOfflineOnly()) {
                    showOfflineNotice(R.string.library_offline_later_toast, label)
                } else {
                    runCatching {
                        startKeptDownloadsAction()
                    }.onSuccess {
                        showOfflineNotice(R.string.library_offline_queued_toast, label)
                    }.onFailure {
                        ManualPinDownloads.markIncomplete(target)
                        showOfflineNotice(R.string.library_offline_keep_failed_toast, label, isError = true)
                    }
                }
            } catch (ce: CancellationException) {
                cancelledByUser = true
                throw ce
            } finally {
                if (pinOperationJobs[target] === downloadJob) {
                    pinOperationJobs.remove(target)
                    _uiState.update { state ->
                        val status = ManualPinDownloads.progress.value[target]
                        state.copy(
                            pinningTargets = if (status == null) state.pinningTargets - target
                            else state.pinningTargets + (target to status),
                        )
                    }
                    if (!cancelledByUser) {
                        refreshLibrarySnapshot()
                    }
                }
            }
        }
        pinOperationJobs[target] = downloadJob
        downloadJob.start()
    }

    /** A playlist that belongs to a mix opens as that mix, with the same menu as everywhere. */
    fun openPlaylistDetail(playlist: FfiPlaylist) {
        _uiState.value.contextualMixes.ofPlaylist(playlist.id)?.let { return openMixDetail(it) }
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
                    comment = listenerComment(playlist.comment),
                    coverArtId = playlist.coverArtId,
                    pinTarget = target,
                    isPinned = state.pinnedTargets.any { it.target == target },
                    tracks = emptyList(),
                    songCount = playlist.songCount.toInt(),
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
                        comment = cur?.takeIf { it.id == playlist.id }?.comment ?: listenerComment(playlist.comment),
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
                    artist = album.artistName,
                    year = album.year,
                    coverArtId = album.coverArtId,
                    pinTarget = target,
                    isPinned = state.pinnedTargets.any { it.target == target },
                    tracks = emptyList(),
                    songCount = album.songCount.toInt(),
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
                        artist = album.artistName,
                        year = album.year,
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
            val (sortedAlbums, tracks) = withContext(Dispatchers.IO) {
                val albums = runCatching { core.listAlbums(artist.id) }
                    .getOrDefault(emptyList())
                    .sortedWith(
                        compareByDescending<FfiAlbum> { it.year ?: 0 }
                            .thenBy { it.name.lowercase() },
                    )
                val albumTracks = albums.flatMap { al ->
                    if (containerDetailGeneration.get() != gen) return@withContext emptyList<FfiAlbum>() to emptyList<FfiTrack>()
                    runCatching { core.listTracksByAlbum(al.id) }.getOrDefault(emptyList())
                }
                albums to albumTracks
            }
            if (containerDetailGeneration.get() != gen) return@launch
            val topTracks = computeArtistTopTracks(tracks)
            val albumCountLabel = if (sortedAlbums.size == 1) "1 album" else "${sortedAlbums.size} albums"
            _uiState.update { state ->
                if (containerDetailGeneration.get() != gen) return@update state
                state.copy(
                    selectedContainer = ContainerDetailUi(
                        id = artist.id,
                        kind = ContainerKind.ARTIST,
                        title = artist.name,
                        subtitle = "$albumCountLabel · ${tracks.size} tracks",
                        coverArtId = artist.coverArtId,
                        pinTarget = target,
                        isPinned = state.pinnedTargets.any { it.target == target },
                        tracks = tracks,
                        artistAlbums = sortedAlbums,
                        artistTopTracks = topTracks,
                        isLoading = false,
                    ),
                )
            }
        }
    }

    private var albumEditionsJob: Job? = null
    private var knownEditions: AlbumEditionsUi? = null

    fun closeContainerDetail() {
        containerDetailJob?.cancel()
        containerDetailJob = null
        containerDetailGeneration.incrementAndGet()
        albumGuardPreviewJob?.cancel()
        albumGuardPreviewJob = null
        albumGuardPreviewGen.incrementAndGet()
        albumEditionsJob?.cancel()
        _uiState.update { it.copy(selectedContainer = null, albumDeletion = null, albumEditions = null) }
    }

    /** Shows the editions of an album. A second look shows the same list, a failed one tries again. */
    fun openAlbumEditions(albumId: String, title: String, artist: String) {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) return
        albumEditionsJob?.cancel()
        val known = knownEditions?.takeIf { it.albumId == albumId }
        _uiState.update { state ->
            // The message stays while a failed lookup is tried again.
            val failed = state.albumEditions?.takeIf { it.albumId == albumId }?.failed == true
            state.copy(albumEditions = known ?: AlbumEditionsUi(albumId, title, artist, failed = failed))
        }
        if (known != null) return
        albumEditionsJob = viewModelScope.launch {
            val found = apiClient.fetchAlbumEditions(cfg, artist, title)
            val answer = AlbumEditionsUi(albumId, title, artist, found.getOrDefault(emptyList()), found.isFailure)
            if (found.isSuccess) knownEditions = answer
            _uiState.update { if (it.albumEditions?.albumId == albumId) it.copy(albumEditions = answer) else it }
        }
    }

    fun dismissAlbumEditions() {
        albumEditionsJob?.cancel()
        _uiState.update { it.copy(albumEditions = null) }
    }

    fun openAlbumEdition(edition: AlbumEditionUi) {
        val artist = _uiState.value.albumEditions?.artist.orEmpty()
        dismissAlbumEditions()
        openRemoteAlbum(edition.asAlbum(artist))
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

    fun openAddToPlaylist(track: FfiTrack) = addSongsToPlaylist(track.title, track.artistName, listOf(track.id))

    fun addSongsToPlaylist(title: String, artist: String, songIds: List<String>) {
        if (_uiState.value.notice?.isConfirmation == true) dismissNotice()
        _uiState.update { it.copy(addToPlaylist = PlaylistAddition(title, artist, songIds.filter(String::isNotBlank))) }
    }

    fun dismissAddToPlaylist() {
        _uiState.update { it.copy(addToPlaylist = null) }
    }

    fun createPlaylist(
        name: String,
        comment: String? = null,
        songIds: List<String> = emptyList(),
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
                    songIds = songIds.ifEmpty { null },
                )
                result.fold(
                    onSuccess = { created ->
                        _uiState.update {
                            it.copy(
                                addToPlaylist = if (songIds.isNotEmpty()) null else it.addToPlaylist,
                            )
                        }
                        showConfirmation(
                            LocalizedContext.wrapSaved(appContext).getString(R.string.library_created_playlist_toast, created.name),
                        )
                        syncAndRefreshPlaylists()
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

    /** Opens the dialog with the songs as they are now, in the order they play. */
    fun startSavingQueue() {
        val state = _uiState.value
        if (state.isRemoteControlling) return
        val songIds = state.effectiveQueueEntries.map { it.track.id }
        if (songIds.isEmpty()) return
        val blocked = R.string.playlists_offline_save_hint.takeIf { state.config.offlineOnly || !state.config.isConfigured }
        _uiState.update { it.copy(saveQueue = SaveQueueUi(songIds, blocked)) }
    }

    fun closeSaveQueue() {
        _uiState.update { if (it.saveQueue?.saving == true) it else it.copy(saveQueue = null) }
    }

    fun saveQueue(name: String) {
        val state = _uiState.value
        val dialog = state.saveQueue ?: return
        if (dialog.saving || dialog.blocked != null || name.isBlank() || !tryAcquirePlaylistMutation()) return
        _uiState.update { it.copy(saveQueue = dialog.copy(saving = true, error = null)) }
        viewModelScope.launch {
            try {
                createPlaylistRequest(state.config, name.trim(), dialog.songIds).fold(
                    onSuccess = { created ->
                        _uiState.update { it.copy(saveQueue = null) }
                        showConfirmation(
                            LocalizedContext.wrapSaved(appContext).getString(R.string.library_created_playlist_toast, created),
                        )
                        syncAndRefreshPlaylists()
                    },
                    onFailure = { err ->
                        android.util.Log.w("SoulbeetPlaylists", "Saving the queue failed (${err.javaClass.simpleName})")
                        _uiState.update { it.copy(saveQueue = dialog.copy(saving = false, error = failureReason(err))) }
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

    fun addToPlaylist(playlist: FfiPlaylist, songs: PlaylistAddition) {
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
                val result = apiClient.addPlaylistTracks(cfg, playlist.id, songs.songIds)
                result.fold(
                    onSuccess = {
                        _uiState.update { it.copy(addToPlaylist = null) }
                        showConfirmation(
                            LocalizedContext.wrapSaved(appContext).getString(R.string.library_added_to_playlist_toast, playlist.name),
                        )
                        syncAndRefreshPlaylists(reloadContainerPlaylistId = playlist.id)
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
                runCatching { SoulbeetWorkScheduler.syncLibrary(appContext, core) }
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
        if (_uiState.value.playback.isPlaying || _uiState.value.playback.playWhenReady) {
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

    internal fun playOnTv(handoff: TvHandoff) {
        val tv = connectController.tvConnect ?: return
        viewModelScope.launch {
            tv.claim(handoff, coreClientProvider()) { _uiState.value }
        }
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
        musicChosen()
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
            val transferring = source.snapshot.activePlay?.playId?.takeIf { source.fromLocalPlayback }
            val transfer = try {
                val frozen = transferring?.let {
                    withContext(Dispatchers.Main) { mediaRepository.freezeTransfer(it, true) }
                }
                executeConnectTransfer(
                    core = core,
                    targetDeviceId = targetDeviceId,
                    source = if (frozen == null) source else source.copy(
                        snapshot = source.snapshot.copy(activePlay = frozen),
                    ),
                    pauseLocalPlayback = {
                        withContext(Dispatchers.Main) {
                            mediaBridge.pause()
                        }
                    },
                    onConnectStateRefreshed = { st ->
                        connectController.updateCachedConnectState(st)
                    },
                )
            } finally {
                if (transferring != null) withContext(Dispatchers.Main + kotlinx.coroutines.NonCancellable) {
                    mediaRepository.freezeTransfer(transferring, false)
                }
            }
            transfer.onSuccess {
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

    /** Nothing may change on the screen when this says so. */
    private fun saysDeviceIsAway(): Boolean {
        val away = _uiState.value.awayDevice ?: return false
        showNotReached(away.name)
        return true
    }

    private fun showNotReached(deviceName: String) =
        showNotice(savedLanguageString(R.string.player_connect_not_reached, deviceName), isError = true)

    private fun sendRemoteCommand(
        command: FfiConnectCommand,
        successNotice: String? = null,
        targetOverride: String? = null,
    ): Boolean {
        val targetId = targetOverride ?: _controlledDeviceId.value ?: return false
        if (targetOverride == null && !_uiState.value.isRemoteControlling) return false
        if (targetOverride == null && saysDeviceIsAway()) return true
        when (command) {
            FfiConnectCommand.Play,
            FfiConnectCommand.Pause,
            FfiConnectCommand.TogglePlay,
            FfiConnectCommand.Next,
            FfiConnectCommand.Previous,
            is FfiConnectCommand.JumpToQueueIndex,
            is FfiConnectCommand.EnqueueNext,
            is FfiConnectCommand.EnqueueLast,
            is FfiConnectCommand.RemoveFromQueue,
            is FfiConnectCommand.ReplaceUpcoming,
            -> musicChosen()
            else -> Unit
        }
        val deviceName = _uiState.value.connectState?.devices
            ?.firstOrNull { it.deviceId == targetId }?.name ?: "remote device"
        val sent = remoteCommands.send(targetId, listOf(command))
        viewModelScope.launch {
            if (!sent.await()) return@launch showNotReached(deviceName)
            when (command) {
                is FfiConnectCommand.EnqueueNext -> confirmQueueAction(command.songIds.size, playNext = true)
                is FfiConnectCommand.EnqueueLast -> confirmQueueAction(command.songIds.size, playNext = false)
                else -> successNotice?.let { showNotice(it.replace("{device}", deviceName)) }
            }
        }
        return true
    }

    private fun sendRemoteLoadQueue(
        songIds: List<String>,
        startIndex: Int,
        targetOverride: String? = null,
        shuffle: Boolean? = null,
        startPositionMs: Long = 0,
    ): Boolean {
        if (songIds.isEmpty()) return false
        val targetId = targetOverride ?: _controlledDeviceId.value ?: return false
        if (targetOverride == null && !_uiState.value.isRemoteControlling) return false
        if (targetOverride == null && saysDeviceIsAway()) return true
        // An album or a playlist was chosen when it was pressed, before its songs were looked up.
        if (targetOverride == null) musicChosen()
        val safeIdx = startIndex.coerceIn(0, songIds.lastIndex)
        val deviceName = _uiState.value.connectState?.devices
            ?.firstOrNull { it.deviceId == targetId }?.name ?: "remote device"
        val loadCommand = FfiConnectCommand.LoadQueue(
            songIds = songIds,
            startIndex = safeIdx.toUInt(),
            startPositionMs = startPositionMs.coerceAtLeast(0).toULong(),
            autoplay = true,
        )
        val sent = remoteCommands.send(targetId, listOfNotNull(shuffle?.let(FfiConnectCommand::SetShuffle), loadCommand))
        viewModelScope.launch {
            if (sent.await()) showNotice("Playing on $deviceName") else showNotReached(deviceName)
        }
        return true
    }

    internal fun onConnectStateUpdated(state: FfiConnectState?) {
        val config = _uiState.value.config
        if (!config.offlineOnly && state?.connected == true && _uiState.value.connectState?.connected != true) {
            when (_uiState.value.playback.endlessSync) {
                FfiEndlessSync.FAILED, FfiEndlessSync.UNAVAILABLE -> retryEndlessSettings()
                else -> Unit
            }
        }
        val selfId = config.deviceId
        if (state?.activeDeviceId == selfId) {
            userDismissedRemoteAutoForDeviceId = null
        }

        val prevControlled = _controlledDeviceId.value
        val prevEffectiveTrackId = _uiState.value.effectivePlayback.currentTrackId
        val nextControlled = if (config.offlineOnly || connectController.tvConnect != null) {
            null
        } else {
            resolveRemoteControlTarget(
                connectState = state,
                selfDeviceId = selfId,
                currentControlledId = prevControlled,
                localPlayback = SoulbeetMediaRepository.shared.playbackState.value.takeIf {
                    phoneQueueChecked && !it.offlineOnly
                },
                dismissedDeviceId = userDismissedRemoteAutoForDeviceId,
                automaticRemote = automaticRemote,
            )
        }

        val prevControlledSnap = _uiState.value.controlledSnapshot
        val away = _uiState.value.lastSeen(nextControlled).takeUnless { state.shows(nextControlled) }
        val nextSnap = if (away != null) {
            away.snapshot
        } else {
            nextControlled?.let { id ->
                state?.snapshots?.get(id) ?: state?.devices?.firstOrNull { it.deviceId == id }?.snapshot
            }
        }
        val snapKey = nextSnap?.let {
            "${nextControlled}:${it.songId}:${it.isPlaying}:${it.positionMs}:${it.updatedAtMs}:${it.updatedAtUnix}:${it.endless}"
        }
        val snapshotChanged = snapKey != lastRemoteSnapshotKey
        if (snapshotChanged) {
            lastRemoteSnapshotKey = snapKey
            remoteSnapshotReceivedWallMs = if (nextSnap != null) System.currentTimeMillis() else null
            if (shouldClearOptimisticRemoteSeek(
                    optimisticRemoteSeek = optimisticRemoteSeek,
                    incomingSnapshot = nextSnap,
                    previousSongId = prevControlledSnap?.songId,
                    nowMs = System.currentTimeMillis(),
                )
            ) {
                optimisticRemoteSeek = null
            }
        }

        if (nextControlled != null && deviceMusic.report(nextControlled, nextSnap, System.currentTimeMillis())) {
            otherMusicPlays()
        }
        if (nextControlled != prevControlled) {
            automaticRemote = nextControlled != null
            _controlledDeviceId.value = nextControlled
            SoulbeetMediaRepository.shared.setRemoteControlling(nextControlled != null)
        }
        // While it is away another device becomes the active one. That ends no control.
        if (away != null) automaticRemote = false

        _uiState.update { cur ->
            val clearOptimistic = snapshotChanged || nextControlled != prevControlled
            cur.copy(
                connectState = state,
                controlledDeviceId = nextControlled,
                awayDevice = away,
                isConnectingConnectWs = if (state?.connected == true) false else cur.isConnectingConnectWs,
                optimisticRemoteVolume = if (clearOptimistic) null else cur.optimisticRemoteVolume,
                optimisticRemoteMuted = if (clearOptimistic) null else cur.optimisticRemoteMuted,
                optimisticRemoteEndless = if (clearOptimistic) null else cur.optimisticRemoteEndless,
                remoteTrackDetails = if (nextControlled == null) null else cur.remoteTrackDetails,
                remoteDiscoveryInfo = if (nextControlled == null) null else cur.remoteDiscoveryInfo,
                remoteQueueTracks = if (nextControlled == null) emptyList() else cur.remoteQueueTracks,
                droppedThere = cur.droppedThere?.takeIf { it == nextSnap?.songId },
            )
        }

        val newEffectiveTrackId = _uiState.value.effectivePlayback.currentTrackId
        if (newEffectiveTrackId != prevEffectiveTrackId) {
            resetLyricsForEffectiveTrackChange()
        }

        if (nextControlled == null) {
            remoteSnapshotHydrator.clear(clearUiState = false)
        } else if (away == null) {
            remoteSnapshotHydrator.onSnapshotUpdate(
                controlledDeviceId = nextControlled,
                snapshot = nextSnap,
                force = nextControlled != prevControlled,
            )
        }
        updateRemotePositionTicker()
        waitForMissingDevice(missing = away != null && state?.connected == true)
    }

    /** Ends control when the device stays away. Time without a connection of this phone does not count. */
    private fun waitForMissingDevice(missing: Boolean) {
        if (!missing) {
            missingDeviceJob?.cancel()
            missingDeviceJob = null
        } else if (missingDeviceJob == null) {
            missingDeviceJob = viewModelScope.launch {
                delay(DEVICE_RETURNS_WITHIN_MS)
                missingDeviceJob = null
                val lost = _uiState.value.awayDevice ?: return@launch
                // Another device is the active one by now. Play has to start here all the same.
                userDismissedRemoteAutoForDeviceId = _uiState.value.connectState?.activeDeviceId
                setControlledDeviceInternal(null, clearDismissed = false)
                showNotice(savedLanguageString(R.string.player_connect_lost, lost.name))
            }
        }
    }

    private fun setControlledDeviceInternal(deviceId: String?, clearDismissed: Boolean) {
        automaticRemote = false
        waitForMissingDevice(missing = false)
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
                awayDevice = null,
                optimisticRemoteVolume = null,
                optimisticRemoteMuted = null,
                optimisticRemoteEndless = null,
                remoteTrackDetails = if (deviceId == null || switchedDevice) null else cur.remoteTrackDetails,
                remoteDiscoveryInfo = if (deviceId == null || switchedDevice) null else cur.remoteDiscoveryInfo,
                remoteQueueTracks = if (deviceId == null || switchedDevice) emptyList() else cur.remoteQueueTracks,
                droppedThere = if (deviceId == null || switchedDevice) null else cur.droppedThere,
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
            SoulbeetApplication.isAppInForeground.value &&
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
        // Nobody knows where the song is until the device is back.
        if (_uiState.value.awayDevice != null) return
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

    internal fun onRevisionsSync(serverEpoch: String, revisions: FfiDomainRevisions) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        oneStarController.load()
        val prevEpoch = lastServerEpoch
        val prevRevs = appliedRevisions
        if (prevEpoch == null || prevRevs == null) {
            // Initial connect: record baseline and trigger a light delta sync to catch mutations
            // made on other devices while this app was closed.
            lastServerEpoch = serverEpoch
            appliedRevisions = revisions
            scheduleCoreDomainSync(delayMs = 300L)
            refreshNotifications(forceList = _uiState.value.notificationsInbox.isOpen)
            return
        }
        lastServerEpoch = serverEpoch
        appliedRevisions = revisions
        if (prevEpoch != serverEpoch) {
            // Server restarted while disconnected: clear orphaned in-flight acquire states that
            // are not backed by an active transfer row, and silently revalidate all domains once.
            clearOrphanedInFlightStatesAfterRestart()
            scheduleCoreDomainSync()
            scheduleMixesDomainRefresh(alsoSyncCore = false)
            refreshNotifications(forceList = _uiState.value.notificationsInbox.isOpen)
            return
        }
        val needsCoreSync = revisions.library > prevRevs.library ||
            revisions.playlists > prevRevs.playlists ||
            revisions.curation > prevRevs.curation ||
            revisions.settings > prevRevs.settings
        val mixesAdvanced = revisions.mixes > prevRevs.mixes ||
            revisions.discovery > prevRevs.discovery
        val settingsAdvanced = revisions.settings > prevRevs.settings
        val notificationsAdvanced = revisions.notifications > prevRevs.notifications
        if (needsCoreSync) {
            scheduleCoreDomainSync()
        }
        if (settingsAdvanced && _uiState.value.showSettingsSheet) refreshDiscoveryHistory()
        if (mixesAdvanced || settingsAdvanced) {
            scheduleMixesDomainRefresh(alsoSyncCore = !needsCoreSync)
        }
        if (notificationsAdvanced) {
            refreshNotifications(forceList = _uiState.value.notificationsInbox.isOpen)
        }
    }

    private fun clearOrphanedInFlightStatesAfterRestart() {
        localAcquireRequestIds.clear()
        pendingAutoDownloadEvents.clear()
        _uiState.update { state ->
            val snap = state.transferSnapshot
            val liveItems = snap?.items.orEmpty()
            val liveGroups = snap?.groups.orEmpty()
            val nextTracks = state.trackAcquireStates.filterValues { st ->
                if (st !is TrackAcquireState.InFlight) return@filterValues true
                liveItems.any { item ->
                    item.isActive && (
                        (!st.batchId.isNullOrBlank() && item.batchId == st.batchId) ||
                            (!st.jobId.isNullOrBlank() && item.id == st.jobId) ||
                            (st.trackedTransferKeys.isNotEmpty() &&
                                (item.id in st.trackedTransferKeys || item.item in st.trackedTransferKeys))
                        )
                }
            }
            val nextAlbums = state.albumDownloadStates.filterValues { st ->
                if (st !is AlbumDownloadState.InFlight) return@filterValues true
                val matchesGroup = liveGroups.any { g ->
                    g.activeCount > 0u && (
                        (!st.batchId.isNullOrBlank() && g.batchId == st.batchId) ||
                            (st.trackedTransferKeys.isNotEmpty() &&
                                g.items.any { it.id in st.trackedTransferKeys || it.item in st.trackedTransferKeys })
                        )
                }
                val matchesItem = st.trackedTransferKeys.isNotEmpty() && liveItems.any { item ->
                    item.isActive && (item.id in st.trackedTransferKeys || item.item in st.trackedTransferKeys)
                }
                matchesGroup || matchesItem
            }
            if (nextTracks.size == state.trackAcquireStates.size &&
                nextAlbums.size == state.albumDownloadStates.size
            ) {
                state
            } else {
                state.copy(
                    trackAcquireStates = nextTracks,
                    albumDownloadStates = nextAlbums,
                )
            }
        }
    }

    @androidx.annotation.VisibleForTesting
    internal fun updateUiStateForTest(transform: (AppUiState) -> AppUiState) {
        _uiState.update(transform)
    }

    internal fun onDomainChanged(
        domain: String,
        rev: ULong,
        curationPatch: FfiCurationPatch?,
        resourceId: String? = null,
    ) {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured || cfg.offlineOnly) return
        if (domain == "settings") oneStarController.load()
        val currentRev = appliedRevisions?.let { cur ->
            when (domain) {
                "library" -> cur.library
                "playlists" -> cur.playlists
                "curation" -> cur.curation
                "mixes" -> cur.mixes
                "discovery" -> cur.discovery
                "settings" -> cur.settings
                "notifications" -> cur.notifications
                else -> null
            }
        }
        if (currentRev != null && rev <= currentRev) {
            return
        }
        if (curationPatch != null) {
            applyRemoteCurationPatch(curationPatch)
        }
        val baseRevs = appliedRevisions ?: FfiDomainRevisions(
            library = 0uL,
            playlists = 0uL,
            curation = 0uL,
            mixes = 0uL,
            discovery = 0uL,
            settings = 0uL,
            notifications = 0uL,
        )
        appliedRevisions = when (domain) {
            "library" -> baseRevs.copy(library = rev)
            "playlists" -> baseRevs.copy(playlists = rev)
            "curation" -> baseRevs.copy(curation = rev)
            "mixes" -> baseRevs.copy(mixes = rev)
            "discovery" -> baseRevs.copy(discovery = rev)
            "settings" -> baseRevs.copy(settings = rev)
            "notifications" -> baseRevs.copy(notifications = rev)
            else -> baseRevs
        }
        when (domain) {
            "library", "playlists", "curation" -> scheduleCoreDomainSync()
            "settings" -> {
                if (resourceId == "scrobble_discovery_previews" && currentRev != null && rev == currentRev + 1uL) {
                    refreshDiscoveryHistory()
                    return
                }
                coreClientProvider()?.let { refreshEndlessSettingsFromCore(it) }
                if (_uiState.value.showSettingsSheet) refreshDiscoveryHistory()
                scheduleCoreDomainSync()
                refreshRemoteDiscoveryData(cfg)
            }
            "mixes", "discovery" -> scheduleMixesDomainRefresh(alsoSyncCore = true)
            "notifications" -> refreshNotifications(forceList = _uiState.value.notificationsInbox.isOpen)
        }
    }

    internal fun applyRemoteCurationPatch(patch: FfiCurationPatch) {
        val songId = patch.songId.trim()
        if (songId.isEmpty()) return
        patch.starred?.let { showRemoteHeart(songId, it) }
        val patchRating = patch.rating?.toInt()?.coerceIn(0, 5)?.takeIf { oneStarRatings.reported(songId, it) }
        val removedFromDiscovery = patch.kept == true || patch.dropped == true
        if (removedFromDiscovery) {
            hiddenTriageIds.update { it + songId }
        }
        if (patch.dropped == true) {
            // Audio-safe cross-device drop cleanup: remove all non-current/upcoming occurrences
            // from the local queue (keeping active playback uninterrupted) and purge local SQLite
            // track + sonic rows so offline Endless never recommends a remotely dropped track.
            mediaRepository.songIsGone(songId)
            removeUpcomingTrackFromQueueAction(songId)
            oneStarRatings.forget(songId)
            viewModelScope.launch(ioDispatcher) {
                coreClientProvider()?.let { core ->
                    runCatching { core.deleteTracksLocal(listOf(songId)) }
                }
            }
        }
        _uiState.update { state ->
            patchTrackAcrossUiState(
                state = state,
                songId = songId,
                starred = null,
                rating = patchRating,
                kept = patch.kept,
                dropped = patch.dropped == true,
            ).afterDecisionElsewhere(patch, songId)
        }
        // Also while another device is controlled: the song that is paused here is the same one.
        mediaRepository.applyCuration(patch.copy(starred = null))
    }

    /** A heart that is newer here than the message of the server stays as it is. */
    private fun showRemoteHeart(songId: String, starred: Boolean) {
        viewModelScope.launch {
            val core = coreClientProvider()
            val isNewerHere = withContext(ioDispatcher) { runCatching { core?.isHeartAhead(songId) }.getOrNull() }
            // Favorites shows it at once, also when no other list has the song.
            val song = if (starred) withContext(ioDispatcher) { runCatching { core?.getTrack(songId) }.getOrNull() } else null
            if (isNewerHere == true || heartPresses.waitsFor(songId)) return@launch
            _uiState.update { showHeart(it, songId, starred, song) }
            showHeartInPlayer(songId, starred)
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
            val localeGenBefore = localeChangeGen.get()
            val synced = withContext(ioDispatcher) {
                runCatching { SoulbeetWorkScheduler.syncLibrary(appContext, activeCore) }.isSuccess
            }
            if (sessionGen.get() != mySessionGen) return@launch
            setFavoritesOutdated(!synced)
            if (synced) {
                reconcileLocaleFromCore(activeCore, localeGenBefore)
                settleWaitingRemovals(cfg)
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

    internal suspend fun refreshLibrarySnapshot(refreshTracks: Boolean = true) {
        val core = coreClientProvider() ?: return
        val gen = librarySnapshotGen.incrementAndGet()
        val hidden = hiddenTriageIds.value
        heartPresses.beginRead()
        showRefusedChanges(core)
        val shownBefore = mediaRepository.playbackState.value.toTrackActionContext()

        withContext(ioDispatcher) {
            val playlists = runCatching { core.listPlaylists() }.getOrDefault(emptyList())
            val artists = runCatching { core.listArtists() }.getOrDefault(emptyList())
            val albums = runCatching { core.listAlbums(null) }.getOrDefault(emptyList())
            val starred = runCatching { core.listStarredTracks() }.getOrNull()
            val synced = runCatching { core.hasSynced() }.getOrDefault(false)
            val linked = synced || runCatching { core.hasMusicServer() }.getOrDefault(false)
            val discovery = runCatching { core.listDiscoveryTriage(pendingOnly = true) }
                .getOrDefault(emptyList())
            val offlineEntries = runCatching {
                core.listOfflineTracks().filter { it.isPlayableOffline() }
            }.getOrDefault(emptyList())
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

            val quickRevision = resumeRevision.get()
            val quickItems = runCatching { core.resumeTiles() }.getOrDefault(emptyList())
                .homeItems(_uiState.value.config.offlineOnly, offlineIds)

            val recent = quickPlay(starred.orEmpty(), offlineTrackObjs)

            val trackSnap = _uiState.value
            val rereadTracks = if (refreshTracks) libraryTracks.reread(core) else null

            // 1. Reload open selectedContainer from SQLite so playlist/album/artist sheets stay live.
            val openContainer = trackSnap.selectedContainer
            val containerGenBefore = containerDetailGeneration.get()
            var refreshedContainerLoaded = false
            var refreshedContainer: ContainerDetailUi? = null
            if (openContainer != null && !openContainer.isLoading) {
                refreshedContainerLoaded = true
                refreshedContainer = when (openContainer.kind) {
                    ContainerKind.USER_PLAYLIST, ContainerKind.SMART_PLAYLIST -> {
                        val pl = playlists.firstOrNull { it.id == openContainer.id }
                        if (pl == null) {
                            null
                        } else {
                            val plTracks = runCatching { core.listTracksByPlaylist(pl.id) }
                                .getOrDefault(openContainer.tracks)
                            openContainer.copy(
                                title = pl.name,
                                subtitle = if (plTracks.size == 1) "1 track" else "${plTracks.size} tracks",
                                comment = listenerComment(pl.comment),
                                coverArtId = pl.coverArtId,
                                tracks = plTracks,
                                slug = pl.slug,
                                playlistKind = pl.kind,
                            )
                        }
                    }
                    ContainerKind.ALBUM -> {
                        val al = albums.firstOrNull { it.id == openContainer.id }
                        if (al == null) {
                            null
                        } else {
                            val alTracks = runCatching { core.listTracksByAlbum(al.id) }
                                .getOrDefault(openContainer.tracks)
                            val subtitle = buildString {
                                append(al.artistName)
                                al.year?.let { y -> append(" · $y") }
                            }
                            openContainer.copy(
                                title = al.name,
                                subtitle = subtitle,
                                artist = al.artistName,
                                year = al.year,
                                coverArtId = al.coverArtId,
                                tracks = alTracks,
                            )
                        }
                    }
                    ContainerKind.ARTIST -> {
                        val ar = artists.firstOrNull { it.id == openContainer.id }
                        if (ar == null) {
                            null
                        } else {
                            val arAlbums = runCatching { core.listAlbums(ar.id) }.getOrDefault(emptyList())
                            val arTracks = arAlbums.flatMap { al ->
                                runCatching { core.listTracksByAlbum(al.id) }.getOrDefault(emptyList())
                            }
                            openContainer.copy(
                                title = ar.name,
                                subtitle = "${ar.albumCount} albums · ${arTracks.size} tracks",
                                coverArtId = ar.coverArtId,
                                tracks = arTracks,
                            )
                        }
                    }
                }
            }

            // 2. Reload open selectedMixDetail and inlineMixPreview tracks from SQLite.
            val openMixDetail = trackSnap.selectedMixDetail
            val refreshedMixDetailTracks: List<FfiTrack>? = if (openMixDetail != null && !openMixDetail.isLoading) {
                val plId = openMixDetail.mix.navidromePlaylistId?.takeIf { it.isNotBlank() }
                val fromPlaylist = plId?.let { id ->
                    runCatching { core.listTracksByPlaylist(id) }.getOrNull()?.takeIf { it.isNotEmpty() }
                }
                fromPlaylist ?: if (openMixDetail.tracks.isNotEmpty()) {
                    val freshById = runCatching { core.getTracksByIds(openMixDetail.tracks.map { it.id }) }
                        .getOrDefault(emptyList())
                        .associateBy { it.id }
                    openMixDetail.tracks.mapNotNull { old -> freshById[old.id] }
                } else {
                    null
                }
            } else {
                null
            }

            val openInlinePreview = trackSnap.inlineMixPreview
            val refreshedInlinePreviewTracks: List<FfiTrack>? =
                if (openInlinePreview != null && !openInlinePreview.isLoading && openInlinePreview.tracks.isNotEmpty()) {
                    val freshById = runCatching { core.getTracksByIds(openInlinePreview.tracks.map { it.id }) }
                        .getOrDefault(emptyList())
                        .associateBy { it.id }
                    openInlinePreview.tracks.mapNotNull { old -> freshById[old.id] }
                } else {
                    null
                }

            // 3. Refresh open Search local results & local ownership across Search / RemoteAlbum / RemoteArtist.
            val openSearchQuery = trackSnap.searchQuery.trim()
            val refreshedLocalSearch: FfiSearchResults? =
                if (openSearchQuery.isNotEmpty() && trackSnap.searchResults != null) {
                    runCatching { core.searchLocal(query = openSearchQuery, limit = 30u) }.getOrNull()
                } else {
                    null
                }

            val freshlyOwnedRemote = HashMap<String, String>()
            val onlineSearchTracks = trackSnap.searchResults?.onlineTracks.orEmpty()
            if (onlineSearchTracks.isNotEmpty()) {
                val localHint = refreshedLocalSearch?.localTracks ?: trackSnap.searchResults?.localTracks.orEmpty()
                freshlyOwnedRemote.putAll(resolveOwnedRemoteTracks(core, onlineSearchTracks, localHint))
            }
            val openRemoteAlbum = trackSnap.remoteAlbumDetail
            if (openRemoteAlbum != null && openRemoteAlbum.tracks.isNotEmpty()) {
                freshlyOwnedRemote.putAll(
                    resolveOwnedRemoteAlbumTracks(core, openRemoteAlbum.album, openRemoteAlbum.tracks, albums),
                )
            }
            val openRemoteArtist = trackSnap.remoteArtistDetail?.detail
            if (openRemoteArtist != null && openRemoteArtist.topTracks.isNotEmpty()) {
                freshlyOwnedRemote.putAll(resolveOwnedRemoteTracks(core, openRemoteArtist.topTracks, emptyList()))
            }

            // Reconcile any in-flight trackAcquireStates against local SQLite library,
            // and prune any stale InLibrary / ownedRemoteTrackIds entries whose song was deleted.
            val referencedOwnedSongIds = LinkedHashSet<String>()
            for (songId in trackSnap.ownedRemoteTrackIds.values) {
                if (songId.isNotBlank()) referencedOwnedSongIds.add(songId)
            }
            for (st in trackSnap.trackAcquireStates.values) {
                if (st is TrackAcquireState.InLibrary && st.songId.isNotBlank()) {
                    referencedOwnedSongIds.add(st.songId)
                }
            }
            val liveReferencedSongIds: Set<String> = if (referencedOwnedSongIds.isNotEmpty()) {
                runCatching { core.getTracksByIds(referencedOwnedSongIds.toList()) }
                    .getOrDefault(emptyList())
                    .mapTo(HashSet()) { it.id }
            } else {
                emptySet()
            }
            val prunedOwnedRemoteKeys = HashSet<String>()
            for ((k, songId) in trackSnap.ownedRemoteTrackIds) {
                if (songId !in liveReferencedSongIds && !freshlyOwnedRemote.containsKey(k)) {
                    prunedOwnedRemoteKeys.add(k)
                }
            }
            val prunedTrackAcquireKeys = HashSet<String>()
            val reconciledTrackStates = HashMap<String, TrackAcquireState>()
            for ((k, st) in trackSnap.trackAcquireStates) {
                when (st) {
                    is TrackAcquireState.InFlight -> {
                        val ownedId = freshlyOwnedRemote[k]
                            ?: findLocalTrackByArtistTitle(core, st.artist, st.title)?.id
                        if (!ownedId.isNullOrBlank()) {
                            reconciledTrackStates[k] = TrackAcquireState.InLibrary(ownedId)
                            freshlyOwnedRemote[k] = ownedId
                        }
                    }
                    is TrackAcquireState.InLibrary -> {
                        if (st.songId !in liveReferencedSongIds) {
                            prunedTrackAcquireKeys.add(k)
                        }
                    }
                    else -> Unit
                }
            }

            // Reconcile any in-flight albumDownloadStates against local SQLite albums,
            // and prune any stale InLibrary entries whose local album was deleted.
            val liveAlbumIds = albums.mapTo(HashSet()) { it.id }
            val prunedAlbumDownloadKeys = HashSet<String>()
            val reconciledAlbumStates = HashMap<String, AlbumDownloadState>()
            for ((k, st) in trackSnap.albumDownloadStates) {
                when (st) {
                    is AlbumDownloadState.InFlight -> {
                        val localMatch = findMatchingLocalAlbum(albums, st.artist, st.albumTitle)
                        if (localMatch != null) {
                            reconciledAlbumStates[k] = AlbumDownloadState.InLibrary(albumId = localMatch.id)
                        }
                    }
                    is AlbumDownloadState.InLibrary -> {
                        if (st.albumId != null && st.albumId !in liveAlbumIds) {
                            prunedAlbumDownloadKeys.add(k)
                        }
                    }
                    else -> Unit
                }
            }

            // 4. Reload active local playback track details, discovery info, and queue tracks.
            val activeLocalTrackId = trackSnap.playback.currentTrackId?.takeIf { it.isNotBlank() }
            val freshCurrentTrack: FfiTrack? = activeLocalTrackId?.let { id ->
                runCatching { core.getTrack(id) }.getOrNull()
            }
            val freshCurrentDiscovery: FfiDiscoveryTrack? = activeLocalTrackId?.let { id ->
                discovery.firstOrNull { it.songId == id }
            }
            val localQueueIds = trackSnap.playback.queueTrackIds
            val freshLocalQueue: List<FfiTrack>? = if (localQueueIds.isNotEmpty()) {
                val byId = runCatching { core.getTracksByIds(localQueueIds) }
                    .getOrDefault(emptyList())
                    .associateBy { it.id }
                if (byId.isNotEmpty()) {
                    val existingById = trackSnap.queueTracks.associateBy { it.id }
                    localQueueIds.mapNotNull { id -> byId[id] ?: existingById[id] }
                } else {
                    null
                }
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
                        if (pinOperationJobs.containsKey(activeTarget) &&
                            activeTarget !in existing && activeTarget !in state.unpinningTargets
                        ) {
                            add(FfiPinState(target = activeTarget, pinnedAt = nowSecs))
                        }
                    }
                }
                val baseContainer = if (refreshedContainerLoaded &&
                    containerDetailGeneration.get() == containerGenBefore &&
                    state.selectedContainer?.id == openContainer?.id
                ) {
                    refreshedContainer
                } else {
                    state.selectedContainer
                }
                val nextContainer = baseContainer?.let { cur ->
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
                val nextMixDetail = if (refreshedMixDetailTracks != null &&
                    state.selectedMixDetail?.mix?.slug == openMixDetail?.mix?.slug &&
                    state.selectedMixDetail?.isLoading == false
                ) {
                    state.selectedMixDetail.copy(tracks = refreshedMixDetailTracks)
                } else {
                    state.selectedMixDetail
                }
                val nextInlinePreview = if (refreshedInlinePreviewTracks != null &&
                    state.inlineMixPreview?.slug == openInlinePreview?.slug &&
                    state.inlineMixPreview?.isLoading == false
                ) {
                    state.inlineMixPreview.copy(tracks = refreshedInlinePreviewTracks)
                } else {
                    state.inlineMixPreview
                }
                val nextSearchResults = if (refreshedLocalSearch != null &&
                    state.searchQuery.trim().equals(openSearchQuery, ignoreCase = true)
                ) {
                    mergeLocalSearchResults(
                        current = state.searchResults,
                        local = refreshedLocalSearch,
                        isOfflineOnly = state.config.offlineOnly,
                    )
                } else {
                    state.searchResults
                }
                val nextOwnedRemoteTrackIds = if (prunedOwnedRemoteKeys.isNotEmpty() || freshlyOwnedRemote.isNotEmpty()) {
                    (state.ownedRemoteTrackIds - prunedOwnedRemoteKeys) + freshlyOwnedRemote
                } else {
                    state.ownedRemoteTrackIds
                }
                val nextTrackAcquireStates = if (prunedTrackAcquireKeys.isNotEmpty() || reconciledTrackStates.isNotEmpty()) {
                    (state.trackAcquireStates - prunedTrackAcquireKeys) + reconciledTrackStates
                } else {
                    state.trackAcquireStates
                }
                val nextAlbumDownloadStates = if (prunedAlbumDownloadKeys.isNotEmpty() || reconciledAlbumStates.isNotEmpty()) {
                    (state.albumDownloadStates - prunedAlbumDownloadKeys) + reconciledAlbumStates
                } else {
                    state.albumDownloadStates
                }
                val sameActiveTrack = activeLocalTrackId != null &&
                    state.playback.currentTrackId == activeLocalTrackId
                val shown = libraryTracks.apply(state, rereadTracks).copy(
                    hasLoadedLibrarySnapshot = true,
                    libraryOpenFailed = false,
                    quickResume = if (quickRevision == resumeRevision.get()) quickItems else state.quickResume,
                    playlists = playlists,
                    artists = artists,
                    albums = albums,
                    starredTracks = starred ?: state.starredTracks,
                    favorites = state.favorites.copy(
                        // Without the credentials it may only be that nobody asked for them yet.
                        linked = if (linked) true else state.favorites.linked,
                        known = synced,
                        unread = starred == null,
                    ),
                    discoveryTracks = discovery,
                    triageDeck = deck,
                    offlineTrackIds = offlineIds,
                    offlineTracks = offlineTrackObjs,
                    pinnedTargets = mergedPins,
                    pinningTargets = state.pinningTargets.filterKeys { pinOperationJobs.containsKey(it) } +
                        ManualPinDownloads.progress.value.filterKeys { target -> mergedPins.any { it.target == target } },
                    selectedContainer = nextContainer,
                    selectedMixDetail = nextMixDetail,
                    inlineMixPreview = nextInlinePreview,
                    searchResults = nextSearchResults,
                    ownedRemoteTrackIds = nextOwnedRemoteTrackIds,
                    trackAcquireStates = nextTrackAcquireStates,
                    albumDownloadStates = nextAlbumDownloadStates,
                    currentTrackDetails = if (sameActiveTrack && freshCurrentTrack != null) {
                        freshCurrentTrack
                    } else {
                        state.currentTrackDetails
                    },
                    currentDiscoveryInfo = if (sameActiveTrack) {
                        freshCurrentDiscovery
                    } else {
                        state.currentDiscoveryInfo
                    },
                    queueTracks = if (sameActiveTrack && freshLocalQueue != null && state.playback.queueTrackIds == localQueueIds) {
                        freshLocalQueue
                    } else {
                        state.queueTracks
                    },
                    cacheStats = cacheStats,
                    outboxSummary = outboxSummary,
                    recentTracks = recent,
                )
                heartPresses.over(shown)
            }
            if (_uiState.value.libraryCategory == LibraryCategory.STATS) loadLibraryInsights()

            // Push fresh active track context to SoulbeetMediaRepository so MiniPlayer and
            // NowPlayingSheet reflect cross-device star/rating/keep/cache changes immediately.
            val latestState = _uiState.value
            if (!latestState.isRemoteControlling &&
                activeLocalTrackId != null &&
                latestState.playback.currentTrackId == activeLocalTrackId &&
                freshCurrentTrack != null &&
                // A decision made here or on the lock screen while this was read is newer.
                mediaRepository.playbackState.value.toTrackActionContext() == shownBefore &&
                librarySnapshotGen.get() == gen
            ) {
                latestState.playback.toTrackActionContext()?.let { ctx ->
                    mediaRepository.updateTrackContext(
                        ctx.copy(
                            // With what was pressed since the read began.
                            isStarred = (latestState.currentTrackDetails ?: freshCurrentTrack).starred,
                            userRating = freshCurrentTrack.userRating.toInt(),
                            isPendingDiscovery = freshCurrentDiscovery != null,
                            discoveryTrackId = freshCurrentDiscovery?.id,
                        ),
                    )
                }
            }
        }
    }

    private suspend fun refreshOutboxAndCacheStats() {
        val core = coreClientProvider() ?: return
        withContext(Dispatchers.IO) {
            val cacheStats = runCatching { core.cacheStats() }.getOrNull()
            val outbox = runCatching { core.outboxSummary() }.getOrNull()
            _uiState.update { it.copy(cacheStats = cacheStats, outboxSummary = outbox) }
        }
        if (showRefusedChanges(core)) refreshLibrarySnapshot()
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

    @Volatile
    private var queueTracksById: Map<String, FfiTrack> = emptyMap()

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
            val willFetchLyrics = trackChanged && state.showLyricsPanel && SoulbeetApplication.isAppInForeground.value
            shouldFetchLyrics = willFetchLyrics
            val canFetchLyricsOnline = state.config.isConfigured && !state.config.offlineOnly
            // A song that moved, left or came back is known. Show the new order at once.
            val known = queueIds.mapNotNull(queueTracksById::get).takeIf { it.size == queueIds.size }
            val loadingQueue = known == null && queueIds.isNotEmpty() && (queueChanged || state.queueTracks.isEmpty())
            state.copy(
                playback = pb,
                currentTrackDetails = if (trackChanged) null else state.currentTrackDetails,
                currentDiscoveryInfo = if (trackChanged) null else state.currentDiscoveryInfo,
                queueTracks = known ?: state.queueTracks,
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
            val loaded = queue.associateBy { it.id }
            queueTracksById = if (queueTracksById.size + loaded.size > MAX_KNOWN_QUEUE_TRACKS) loaded else queueTracksById + loaded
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

    private fun showConfirmation(message: String) {
        postNotice(UiNotice(message, isConfirmation = true), CONFIRMATION_DURATION_MS)
    }

    private fun showNotice(message: String, isError: Boolean = false) {
        // As long as it takes to read, like on the other clients.
        val error = (message.length * NOTICE_MS_PER_LETTER).coerceIn(ERROR_NOTICE_DURATION_MS, LONGEST_NOTICE_MS)
        postNotice(UiNotice(message, isError = isError), if (isError) error else INFO_NOTICE_DURATION_MS)
    }

    private fun postNotice(next: UiNotice, durationMs: Long) {
        bannerClearJob?.cancel()
        _uiState.update { it.copy(notice = next) }
        val timeout = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            appContext.getSystemService(AccessibilityManager::class.java)
                ?.getRecommendedTimeoutMillis(durationMs.toInt(), AccessibilityManager.FLAG_CONTENT_TEXT)
                ?.toLong() ?: durationMs
        } else {
            durationMs
        }
        bannerClearJob = viewModelScope.launch {
            delay(timeout)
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
        private const val UNDO_QUEUE = "queue"
        /** The next Drop sends the one before. */
        private const val UNDO_DROPS = "drops"
        /** Nothing shortens the five seconds of a deletion, so several can wait. */
        private const val UNDO_DELETIONS = "deletions"
        private const val UNDO_OFFLINE = "offline"
        private const val UNDO_HEARTS = "hearts"

        /** How long signing out asks what became of a deletion without an answer. */
        private const val LAST_QUESTION_MS = 1_000L
        private const val MAX_KNOWN_QUEUE_TRACKS = 4_000
        private const val CONFIRMATION_DURATION_MS = 1_800L
        private const val INFO_NOTICE_DURATION_MS = 3_000L
        private const val ERROR_NOTICE_DURATION_MS = 4_500L
        private const val LONGEST_NOTICE_MS = 8_000L
        private const val NOTICE_MS_PER_LETTER = 55L
        private const val ACTION_NOTICE_DURATION_MS = 8_000L
        private const val LOCAL_SEARCH_DEBOUNCE_MS = 60L
        private const val REMOTE_SEARCH_DEBOUNCE_MS = 250L
        private const val COARSE_LOCATION_DELTA_THRESHOLD = 0.05
        private const val DISCOVERY_PROGRESS_POLL_INTERVAL_MS = 4_000L
        private const val MAX_DISCOVERY_PROGRESS_POLL_ERRORS = 3
        private const val AUTO_DOWNLOAD_BUFFER_TTL_MS = 30_000L
        private const val MAX_BUFFERED_AUTO_DOWNLOAD_EVENTS = 16
        private const val ORPHAN_ACTIVE_TRANSFER_TIMEOUT_MS = 20_000L
        private const val ORPHAN_INFLIGHT_MAX_TIMEOUT_MS = 15L * 60L * 1_000L
        private const val FOREGROUND_SHARE_BANNER_DURATION_MS = 6_000L
        private const val SHARED_BATCH_POLL_INTERVAL_MS = 3_000L
        private const val SHARED_BATCH_POLL_MAX_ATTEMPTS = 10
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

private fun MediaPlaybackUiState.hasLocalSession(): Boolean =
    isPlaying || playWhenReady || isBuffering || !currentTrackId.isNullOrBlank() || queueTrackIds.isNotEmpty()

// A null playback state means the phone has not finished checking its saved queue.
internal fun resolveRemoteControlTarget(
    connectState: FfiConnectState?,
    selfDeviceId: String,
    currentControlledId: String?,
    localPlayback: MediaPlaybackUiState?,
    dismissedDeviceId: String?,
    automaticRemote: Boolean = false,
): String? {
    if (currentControlledId != null) {
        if (currentControlledId == selfDeviceId) return null
        if (automaticRemote && (localPlayback == null || localPlayback.hasLocalSession())) return null
        // A short break ends nothing: the device comes back, or [MainViewModel] gives up on it.
        if (!connectState.shows(currentControlledId)) return currentControlledId
        if (automaticRemote && connectState?.activeDeviceId != currentControlledId) return null
        return currentControlledId
    }

    if (connectState == null || !connectState.connected) return null
    if (localPlayback == null || localPlayback.hasLocalSession() || selfDeviceId.isBlank()) return null
    val activeId = connectState.activeDeviceId ?: return null
    if (activeId.isBlank() || activeId == selfDeviceId || activeId == dismissedDeviceId) return null
    val activeDev = connectState.devices.firstOrNull { it.deviceId == activeId } ?: return null
    val activeSnap = connectState.snapshots[activeId] ?: activeDev.snapshot
    return activeId.takeIf { activeSnap?.isPlaying == true && activeSnap.hasTransferableContent() }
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

private fun AppUiState.findStarSource(songId: String): FfiTrack? =
    currentTrackDetails?.takeIf { it.id == songId }
        ?: remoteTrackDetails?.takeIf { it.id == songId }
        ?: queueTracks.firstOrNull { it.id == songId }
        ?: remoteQueueTracks.firstOrNull { it.id == songId }
        ?: libraryTracks.firstOrNull { it.id == songId }
        ?: recentTracks.firstOrNull { it.id == songId }
        ?: offlineTracks.firstOrNull { it.id == songId }
        ?: selectedContainer?.tracks?.firstOrNull { it.id == songId }
        ?: selectedMixDetail?.tracks?.firstOrNull { it.id == songId }
        ?: inlineMixPreview?.tracks?.firstOrNull { it.id == songId }
        ?: searchResults?.localTracks?.firstOrNull { it.id == songId }
        ?: triageDeck.firstNotNullOfOrNull { it.track?.takeIf { t -> t.id == songId } }

// Preserve unrelated changes, including new items inserted ahead of the restored one.
private fun <T> List<T>.restoreItem(previous: List<T>, id: String, key: (T) -> String?): List<T> {
    val index = previous.indexOfFirst { key(it) == id }
    if (index < 0) return filterNot { key(it) == id }
    if (any { key(it) == id }) return this
    val following = previous.subList(index + 1, previous.size).mapTo(HashSet(), key)
    val before = indexOfFirst { key(it) in following }
    return toMutableList().apply {
        add(if (before < 0) size else before, previous[index])
    }
}

internal fun restoreStarToggle(
    state: AppUiState,
    previous: AppUiState,
    songId: String,
    wasStarred: Boolean,
): AppUiState {
    val patched = patchTrackAcrossUiState(
        state, songId, starred = wasStarred, rating = null, kept = null, dropped = false,
        restoreDiscovery = previous.findStarSource(songId)?.isDiscovery,
    )
    val favorites = state.starredTracks.restoreItem(previous.starredTracks, songId) { it.id }
    return patched.copy(
        starredTracks = favorites,
        recentTracks = if (wasStarred) quickPlay(favorites, patched.offlineTracks) else patched.recentTracks,
        triageDeck = state.triageDeck.restoreItem(previous.triageDeck, songId) { it.discovery.songId },
        currentDiscoveryInfo = if (state.currentTrackDetails?.id == songId) {
            previous.currentDiscoveryInfo?.takeIf { it.songId == songId }
        } else {
            state.currentDiscoveryInfo
        },
        remoteDiscoveryInfo = if (state.remoteTrackDetails?.id == songId) {
            previous.remoteDiscoveryInfo?.takeIf { it.songId == songId }
        } else {
            state.remoteDiscoveryInfo
        },
    )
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
        // Nothing is known about the song yet, or only about the one before it.
        state.isRemoteControlling && state.controlledSnapshot?.songId == trackId -> {
            val snap = state.controlledSnapshot!!
            buildFallbackFfiTrack(
                songId = trackId,
                title = snap.title.orEmpty(),
                artist = snap.artist.orEmpty(),
                album = snap.album.orEmpty(),
                coverArtId = snap.coverArtId,
                durationMs = snap.durationMs,
                isDiscovery = if (starred) false else snap.isPendingDiscovery,
            ).copy(starred = starred, userRating = snap.rating?.toLong() ?: 0L)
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
        state.isRemoteControlling && state.controlledSnapshot?.songId == trackId -> {
            val snap = state.controlledSnapshot!!
            buildFallbackFfiTrack(
                songId = trackId,
                title = snap.title.orEmpty(),
                artist = snap.artist.orEmpty(),
                album = snap.album.orEmpty(),
                coverArtId = snap.coverArtId,
                durationMs = snap.durationMs,
                isDiscovery = snap.isPendingDiscovery,
            ).copy(userRating = clamped, starred = snap.starred ?: false)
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

internal data class ResolvedAcquireKey(
    val key: String,
)

internal fun albumDownloadKey(album: FfiOnlineAlbumMatch): String {
    val id = album.id.trim()
    if (id.isNotEmpty()) return "alb:${id.lowercase(java.util.Locale.ROOT)}"
    val artist = album.artist.trim().lowercase(java.util.Locale.ROOT)
    val title = album.title.trim().lowercase(java.util.Locale.ROOT)
    return "alb:$artist::$title"
}

/**
 * Resolves the `trackAcquireStates` map key for an incoming WS [FfiAcquireAndPlayEvent],
 * mirroring Web's correlation order:
 * 1. Exact `requestId` match on an `InFlight` entry.
 * 2. Direct `acquireTrackKey(recordingMbid, artist, title)` match.
 * 3. Unique `InFlight` entry whose normalized `(artist, title)` matches (covering WS events
 *    that race ahead of the HTTP `Started` response for provider-ID-keyed rows).
 */
internal fun resolveAcquireEventKey(
    states: Map<String, TrackAcquireState>,
    event: FfiAcquireAndPlayEvent,
): ResolvedAcquireKey {
    val reqId = event.requestId.trim()
    if (reqId.isNotEmpty()) {
        val byReq = states.entries.firstOrNull { (_, st) ->
            st is TrackAcquireState.InFlight && st.requestId == reqId
        }
        if (byReq != null) {
            return ResolvedAcquireKey(byReq.key)
        }
    }

    val directKey = acquireTrackKey(
        mbid = event.recordingMbid,
        artist = event.artist,
        title = event.title,
    )
    if (states.containsKey(directKey)) {
        return ResolvedAcquireKey(directKey)
    }

    val normArtist = normalizeOwnershipToken(event.artist)
    val normTitle = normalizeOwnershipToken(event.title)
    if (normArtist.isNotEmpty() && normTitle.isNotEmpty()) {
        val matches = states.entries.filter { (_, st) ->
            st is TrackAcquireState.InFlight &&
                normalizeOwnershipToken(st.artist) == normArtist &&
                normalizeOwnershipToken(st.title) == normTitle
        }
        if (matches.size == 1) {
            return ResolvedAcquireKey(matches[0].key)
        }
        val pendingWithoutReqId = matches.filter { (_, st) ->
            st is TrackAcquireState.InFlight && st.requestId.isNullOrBlank()
        }
        if (pendingWithoutReqId.size == 1) {
            return ResolvedAcquireKey(pendingWithoutReqId[0].key)
        }
    }

    return ResolvedAcquireKey(directKey)
}

internal fun autoDownloadEventBatchId(event: FfiAutoDownloadEvent): String = when (event) {
    is FfiAutoDownloadEvent.Searching -> event.batchId
    is FfiAutoDownloadEvent.ScoringResults -> event.batchId
    is FfiAutoDownloadEvent.PickedSource -> event.batchId
    is FfiAutoDownloadEvent.Downloading -> event.batchId
    is FfiAutoDownloadEvent.FallbackToManual -> event.batchId
    is FfiAutoDownloadEvent.Failed -> event.batchId
}

internal fun findAlbumDownloadByBatchId(
    states: Map<String, AlbumDownloadState>,
    batchId: String,
): Pair<String, AlbumDownloadState>? {
    if (batchId.isBlank()) return null
    val matched = states.entries.firstOrNull { (_, st) ->
        when (st) {
            is AlbumDownloadState.InFlight -> st.batchId == batchId
            is AlbumDownloadState.NeedsManualChoice -> st.batchId == batchId
            is AlbumDownloadState.InLibrary,
            is AlbumDownloadState.Imported,
            is AlbumDownloadState.NeedsAttention,
            is AlbumDownloadState.Failed,
            -> false
        }
    } ?: return null
    return matched.key to matched.value
}

internal fun friendlyAcquireFailureMessage(raw: String?): String {
    val trimmed = raw?.trim().orEmpty()
    if (trimmed.isEmpty()) return "Couldn't get this right now. Try again."
    val lower = trimmed.lowercase(java.util.Locale.ROOT)
    return when {
        "no usable" in lower || "no download backend" in lower || "no backend" in lower ->
            "No download source is connected right now."
        "timed out" in lower || "timeout" in lower || "sockettimeout" in lower ->
            "Timed out waiting for a source. Try again."
        "offline" in lower || "connect online" in lower ->
            "Connect online to download."
        "queue download http" in lower ||
            "unexpected download queue response" in lower ||
            "none of the selected files could be queued" in lower ||
            "search id" in lower ||
            "invalid album id" in lower ||
            "hydrate" in lower ->
            "Couldn't start this download right now. Try again."
        "search start http" in lower ||
            "search poll http" in lower ||
            "http 5" in lower ||
            "http 4" in lower ||
            "failed to connect" in lower ||
            "unable to resolve host" in lower ||
            "connection refused" in lower ||
            "connection reset" in lower ||
            "broken pipe" in lower ||
            "unexpected end of stream" in lower ||
            "unknownhost" in lower ||
            "connectexception" in lower ||
            "socketexception" in lower ||
            "eofexception" in lower ||
            "network is unreachable" in lower ->
            "Couldn't reach the server right now. Try again."
        "slskd" in lower ||
            "ytdlp" in lower ||
            "yt-dlp" in lower ||
            "airdcpp" in lower ||
            "gdstudio" in lower ||
            "beets" in lower ||
            "navidrome" in lower ||
            "subsonic" in lower ||
            "core client" in lower ||
            "uniffi" in lower ||
            "sqlx" in lower ||
            "sqlite" in lower ||
            "exception" in lower ->
            "Couldn't start this download right now. Try again."
        else -> trimmed.replace("\u2014", ":").take(140)
    }
}

internal fun normalizeOwnershipToken(raw: String): String =
    raw.trim()
        .lowercase(java.util.Locale.ROOT)
        .replace(Regex("""\s+"""), " ")

internal fun findMatchingLocalAlbum(
    albums: List<FfiAlbum>,
    artist: String,
    title: String,
): FfiAlbum? {
    val normArtist = normalizeOwnershipToken(artist)
    val normTitle = normalizeOwnershipToken(title)
    if (normTitle.isEmpty()) return null
    return albums.firstOrNull { al ->
        normalizeOwnershipToken(al.name) == normTitle &&
            (normArtist.isEmpty() || normalizeOwnershipToken(al.artistName) == normArtist)
    }
}

internal suspend fun findLocalTrackByArtistTitle(
    core: CoreClient,
    artist: String,
    title: String,
): FfiTrack? {
    val normTitle = normalizeOwnershipToken(title)
    if (normTitle.isEmpty()) return null
    val normArtist = normalizeOwnershipToken(artist)
    val results = runCatching { core.searchLocal(query = title.trim(), limit = 15u) }.getOrNull()
        ?: return null
    return results.localTracks.firstOrNull { tr ->
        normalizeOwnershipToken(tr.title) == normTitle &&
            (normArtist.isEmpty() || normalizeOwnershipToken(tr.artistName) == normArtist)
    }
}

internal suspend fun resolveOwnedRemoteTracks(
    core: CoreClient,
    remoteTracks: List<FfiOnlineTrackMatch>,
    localTracksHint: List<FfiTrack>,
): Map<String, String> {
    if (remoteTracks.isEmpty()) return emptyMap()
    val owned = HashMap<String, String>()
    val hintByPair = HashMap<Pair<String, String>, String>()
    for (tr in localTracksHint) {
        val pair = normalizeOwnershipToken(tr.artistName) to normalizeOwnershipToken(tr.title)
        if (pair.second.isNotEmpty()) {
            hintByPair.putIfAbsent(pair, tr.id)
        }
    }
    for (match in remoteTracks) {
        val key = acquireTrackKey(match)
        val pair = normalizeOwnershipToken(match.artist) to normalizeOwnershipToken(match.title)
        val fromHint = hintByPair[pair]
        if (fromHint != null) {
            owned[key] = fromHint
            continue
        }
        val local = findLocalTrackByArtistTitle(core, match.artist, match.title)
        if (local != null) {
            owned[key] = local.id
        }
    }
    return owned
}

internal suspend fun resolveOwnedRemoteAlbumTracks(
    core: CoreClient,
    album: FfiOnlineAlbumMatch,
    remoteTracks: List<FfiOnlineTrackMatch>,
    localAlbums: List<FfiAlbum>,
): Map<String, String> {
    if (remoteTracks.isEmpty()) return emptyMap()
    val localAlbum = findMatchingLocalAlbum(localAlbums, album.artist, album.title)
    val hint = if (localAlbum != null) {
        runCatching { core.listTracksByAlbum(localAlbum.id) }.getOrDefault(emptyList())
    } else {
        emptyList()
    }
    return resolveOwnedRemoteTracks(core, remoteTracks, hint)
}

internal fun shouldClearOptimisticRemoteSeek(
    optimisticRemoteSeek: Pair<Long, Long>?,
    incomingSnapshot: FfiPlaybackSnapshot?,
    previousSongId: String?,
    nowMs: Long = System.currentTimeMillis(),
): Boolean {
    val opt = optimisticRemoteSeek ?: return false
    if (incomingSnapshot == null) return true
    if (previousSongId != null && incomingSnapshot.songId != previousSongId) return true
    val holdExpired = (nowMs - opt.second) >= 1_500L
    if (holdExpired) return true
    val snapTsMs = when {
        incomingSnapshot.updatedAtMs > 0L -> incomingSnapshot.updatedAtMs
        incomingSnapshot.updatedAtUnix > 0L -> incomingSnapshot.updatedAtUnix * 1_000L
        else -> 0L
    }
    return snapTsMs >= opt.second
}

internal fun patchTrackAcrossUiState(
    state: AppUiState,
    songId: String,
    starred: Boolean?,
    rating: Int?,
    kept: Boolean?,
    dropped: Boolean,
    restoreDiscovery: Boolean? = null,
    song: FfiTrack? = null,
): AppUiState {
    if (songId.isBlank()) return state
    val ratingLong = rating?.coerceIn(0, 5)?.toLong()
    val clearDiscovery = kept == true || dropped || starred == true

    fun patchSingleTrack(t: FfiTrack): FfiTrack {
        if (t.id != songId) return t
        return t.copy(
            starred = starred ?: t.starred,
            userRating = ratingLong ?: t.userRating,
            isDiscovery = restoreDiscovery ?: (if (clearDiscovery) false else t.isDiscovery),
        )
    }

    fun patchTrackList(list: List<FfiTrack>): List<FfiTrack> {
        if (list.none { it.id == songId }) return list
        return if (dropped) {
            list.filterNot { it.id == songId }
        } else {
            list.map(::patchSingleTrack)
        }
    }

    val updatedCurrent = state.currentTrackDetails?.let { t ->
        if (t.id == songId) patchSingleTrack(t) else t
    }
    val updatedCurrentDiscovery = if (clearDiscovery && state.currentDiscoveryInfo?.songId == songId) {
        null
    } else {
        state.currentDiscoveryInfo
    }
    val updatedRemote = state.remoteTrackDetails?.let { t ->
        if (t.id == songId) patchSingleTrack(t) else t
    }
    val updatedRemoteDiscovery = if (clearDiscovery && state.remoteDiscoveryInfo?.songId == songId) {
        null
    } else {
        state.remoteDiscoveryInfo
    }
    val updatedQueue = patchTrackList(state.queueTracks)
    // The rows of another device stay until that device takes one out: their places count in its queue.
    val updatedRemoteQueue = state.remoteQueueTracks.map(::patchSingleTrack)
    val updatedLibraryTracks = patchTrackList(state.libraryTracks)
    val updatedStarredTracks = when {
        dropped || starred == false -> state.starredTracks.filterNot { it.id == songId }
        // Rating patches can repeat the existing star flag.
        starred == true && state.starredTracks.none { it.id == songId } -> {
            val sourceTrack = state.findStarSource(songId) ?: song
            if (sourceTrack != null) {
                listOf(patchSingleTrack(sourceTrack)) + state.starredTracks
            } else {
                state.starredTracks
            }
        }
        starred == true || ratingLong != null -> patchTrackList(state.starredTracks)
        else -> state.starredTracks
    }
    val updatedOfflineTracks = patchTrackList(state.offlineTracks)
    val updatedRecentTracks = if (starred == false && state.starredTracks.any { it.id == songId }) {
        quickPlay(updatedStarredTracks, updatedOfflineTracks)
    } else {
        patchTrackList(state.recentTracks)
    }
    val updatedOfflineIds = if (dropped) state.offlineTrackIds - songId else state.offlineTrackIds
    val updatedTriageDeck = if (clearDiscovery) {
        state.triageDeck.filterNot { it.discovery.songId == songId }
    } else {
        state.triageDeck
    }
    val updatedSelectedContainer = state.selectedContainer?.let { container ->
        val nextTracks = patchTrackList(container.tracks)
        if (nextTracks === container.tracks) container else container.copy(tracks = nextTracks)
    }
    val updatedSelectedMixDetail = state.selectedMixDetail?.let { detail ->
        val nextTracks = patchTrackList(detail.tracks)
        if (nextTracks === detail.tracks) detail else detail.copy(tracks = nextTracks)
    }
    val updatedInlineMixPreview = state.inlineMixPreview?.let { preview ->
        val nextTracks = patchTrackList(preview.tracks)
        if (nextTracks === preview.tracks) preview else preview.copy(tracks = nextTracks)
    }
    val updatedSearchResults = state.searchResults?.let { res ->
        val nextLocal = patchTrackList(res.localTracks)
        if (nextLocal === res.localTracks) res else res.copy(localTracks = nextLocal)
    }
    val updatedOwnedRemoteTrackIds = if (dropped && state.ownedRemoteTrackIds.containsValue(songId)) {
        state.ownedRemoteTrackIds.filterValues { it != songId }
    } else {
        state.ownedRemoteTrackIds
    }
    val updatedTrackAcquireStates = if (dropped &&
        state.trackAcquireStates.values.any { (it as? TrackAcquireState.InLibrary)?.songId == songId }
    ) {
        state.trackAcquireStates.filterValues { st ->
            (st as? TrackAcquireState.InLibrary)?.songId != songId
        }
    } else {
        state.trackAcquireStates
    }

    return state.copy(
        currentTrackDetails = updatedCurrent,
        currentDiscoveryInfo = updatedCurrentDiscovery,
        remoteTrackDetails = updatedRemote,
        remoteDiscoveryInfo = updatedRemoteDiscovery,
        queueTracks = updatedQueue,
        remoteQueueTracks = updatedRemoteQueue,
        libraryTracks = updatedLibraryTracks,
        starredTracks = updatedStarredTracks,
        recentTracks = updatedRecentTracks,
        offlineTracks = updatedOfflineTracks,
        offlineTrackIds = updatedOfflineIds,
        triageDeck = updatedTriageDeck,
        selectedContainer = updatedSelectedContainer,
        selectedMixDetail = updatedSelectedMixDetail,
        inlineMixPreview = updatedInlineMixPreview,
        searchResults = updatedSearchResults,
        ownedRemoteTrackIds = updatedOwnedRemoteTrackIds,
        trackAcquireStates = updatedTrackAcquireStates,
    )
}


data class DiscoveryHistoryState(
    internal val policy: FfiDiscoveryHistory? = null,
    val loading: Boolean = true,
    val saving: Boolean = false,
    val failed: Boolean = false,
) {
    val enabled: Boolean get() = policy?.enabled == true
    val supported: Boolean get() = policy != null
}
