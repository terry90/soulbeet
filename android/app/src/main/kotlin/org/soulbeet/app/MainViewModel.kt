package org.soulbeet.app

import android.app.Application
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.view.accessibility.AccessibilityManager
import androidx.annotation.StringRes
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelChildren
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.buffer
import kotlinx.coroutines.flow.catch
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.emptyFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOn
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.job
import kotlinx.coroutines.joinAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.plus
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeout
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
import org.soulbeet.app.data.SignInException
import org.soulbeet.app.data.sessionClaims
import org.soulbeet.app.data.FavoriteEraPortraitUi
import org.soulbeet.app.data.FolderAnswer
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.data.HourWindowUi
import org.soulbeet.app.data.ImportFailure
import org.soulbeet.app.data.IncomingRoute
import org.soulbeet.app.data.KeptImportUi
import org.soulbeet.app.data.LibraryImportActions
import org.soulbeet.app.data.LibraryImportController
import org.soulbeet.app.data.LibraryImportsUiState
import org.soulbeet.app.data.LinkDeviceController
import org.soulbeet.app.data.LinkDeviceState
import org.soulbeet.app.data.LivingMixFilterTab
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchPickerUiState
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
import org.soulbeet.app.data.OfflineChange
import org.soulbeet.app.data.OfflineMode
import org.soulbeet.app.data.OfflineQuestion
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.RisingArtistPortraitUi
import org.soulbeet.app.data.SaveVibeMixRequestUi
import org.soulbeet.app.data.ServerAnswerException
import org.soulbeet.app.data.SettingNotSaved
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
import org.soulbeet.app.data.allowsChanges
import org.soulbeet.app.data.defaultVibePresets
import org.soulbeet.app.data.deleteCoreStore
import org.soulbeet.app.data.holdsRequests
import org.soulbeet.app.data.deletionLooks
import org.soulbeet.app.data.deletionWords
import org.soulbeet.app.data.failureReason
import org.soulbeet.app.data.formatShareError
import org.soulbeet.app.data.notRemovedNotice
import org.soulbeet.app.data.parseAudioQualityProfile
import org.soulbeet.app.data.sameDisplayMixes
import org.soulbeet.app.data.serverIsAway
import org.soulbeet.app.data.solvedText
import org.soulbeet.app.data.withTransfers
import org.soulbeet.app.data.words
import org.soulbeet.app.tv.TvHandoff
import org.soulbeet.app.ui.components.isActiveMixSlug
import org.soulbeet.app.ui.components.normalizeMixSlug
import org.soulbeet.app.tv.tvPlaybackActive
import org.soulbeet.app.ui.components.resolvePlaylistSleeveSlug
import org.soulbeet.app.ui.screens.PlaylistImportActions
import org.soulbeet.app.ui.screens.albumFailure
import org.soulbeet.app.ui.screens.downloadFailure
import org.soulbeet.app.ui.screens.line
import org.soulbeet.app.ui.screens.isCleartextNonPrivateUrl
import org.soulbeet.app.ui.screens.notice
import org.soulbeet.app.ui.screens.openWord
import org.soulbeet.app.ui.screens.problemText
import org.soulbeet.core.CatalogArtistListener
import org.soulbeet.core.CatalogSearchListener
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
import org.soulbeet.core.FfiCatalogEnd
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDiagnosis
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDomainRevisions
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiEndlessSync
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportStatus
import org.soulbeet.core.FfiLibraryStats
import org.soulbeet.core.FfiManualReason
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
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.core.FfiWaiting
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.ClipPlayer
import org.soulbeet.media.ClipSound
import org.soulbeet.media.SessionSignInRequired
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
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.R as MediaR
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.DiscoveryPlayWorker
import org.soulbeet.media.ElsewhereAct
import org.soulbeet.media.SoulbeetWorkScheduler
import org.soulbeet.media.endlessFeelToKey
import org.soulbeet.media.isPlayableOffline
import org.soulbeet.media.isSeasonal
import org.soulbeet.media.leavesWithSeason
import org.soulbeet.media.normalizeEndlessFeelKey
import org.soulbeet.media.parseEndlessFeel
import java.io.IOException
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

/** A page of the catalog. They lie over each other, and Back takes the last one away. */
sealed interface CatalogPage {
    /** Its answer finds it by this, whatever was opened over it since. */
    val turn: Long
    val name: String

    /** It is asked for, whether it shows anything yet or not. */
    val isLoading: Boolean get() = false
}

data class RemoteAlbumDetailUi(
    val album: FfiOnlineAlbumMatch,
    val tracks: List<FfiOnlineTrackMatch> = emptyList(),
    override val isLoading: Boolean = true,
    /** Why the page could not be shown. It stays while it is asked for again. */
    val miss: FfiCatalogEnd? = null,
    override val turn: Long = 0L,
) : CatalogPage {
    override val name get() = album.title
}

data class RemoteArtistDetailUi(
    val artist: FfiOnlineArtistMatch,
    val detail: FfiRemoteArtistDetail? = null,
    override val isLoading: Boolean = true,
    /** Why the page could not be shown. It stays while it is asked for again. */
    val miss: FfiCatalogEnd? = null,
    override val turn: Long = 0L,
    /** The listener got to the albums, so none of them may move by itself any more. */
    val hasSeenAlbums: Boolean = false,
    /** Albums that came after that. They are offered, and shown over the others when asked for. */
    val late: List<FfiOnlineAlbumMatch> = emptyList(),
) : CatalogPage {
    override val name get() = artist.name

    internal fun taking(stage: FfiRemoteArtistDetail): RemoteArtistDetailUi {
        val page = copy(artist = stage.artist, detail = stage, isLoading = false, miss = null)
        val shown = detail?.takeIf { hasSeenAlbums } ?: return page
        val known = shown.albums.flatMapTo(HashSet()) { listOfNotNull(it.id, it.releaseGroupMbid) }
        return page.copy(
            detail = shown.copy(albumsPending = stage.albumsPending),
            late = stage.albums.filterNot { it.id in known || it.releaseGroupMbid in known },
        )
    }

    internal fun withLate() = copy(detail = detail?.let { it.copy(albums = late + it.albums) }, late = emptyList())
}

/** A song of the catalog that has no album to show it on. */
data class RemoteSongDetailUi(
    val song: FfiOnlineTrackMatch,
    override val turn: Long = 0L,
) : CatalogPage {
    override val name get() = song.title
}

sealed interface TrackAcquireState {
    /** What was asked of the server. A song that is simply there was never asked for. */
    val request: InFlight? get() = null

    data class InFlight(
        val requestId: String? = null,
        val jobId: String? = null,
        val batchId: String? = null,
        val trackedTransferKeys: Set<String> = emptySet(),
        /** The transfers that ran before it was asked for, so none of them is its own. */
        val earlierTransfers: Set<String> = emptySet(),
        val artist: String,
        val title: String,
        val album: String? = null,
        val recordingMbid: String? = null,
        val durationSecs: Long? = null,
        val catalogKey: String? = null,
        val disc: UInt? = null,
        val position: UInt? = null,
        val startedAtMs: Long = System.currentTimeMillis(),
        /** Whether files were sent for, so the transfers would list it. */
        val hasFiles: Boolean = false,
        /** Its end was missed, and nobody can say what became of it. News that still comes counts. */
        val isUnconfirmed: Boolean = false,
        /** The song as another app sent it to the library. Its listener may be anywhere when it needs a source. */
        val shared: FfiOnlineTrackMatch? = null,
        /**
         * What was chosen to play when the song was asked for. It plays once it is there, unless
         * something else was chosen since. Null for a download that never starts music.
         */
        val plays: Pair<Long, String?>?,
    ) : TrackAcquireState {
        override val request get() = this
    }

    data class InLibrary(
        val songId: String,
    ) : TrackAcquireState

    data class NeedsManualChoice(
        val searchId: String,
        val candidates: List<FfiAcquireChoiceCandidate>,
        val bestScore: Double,
        val threshold: Double,
        override val request: InFlight,
    ) : TrackAcquireState

    /** Downloaded, and what is left to do with it is on the Transfers list. */
    data class NeedsAttention(
        override val request: InFlight,
        /** Why nobody could say how it ended. */
        val doubt: String? = null,
    ) : TrackAcquireState

    data class Failed(
        val message: String,
        override val request: InFlight,
    ) : TrackAcquireState
}

sealed interface AlbumDownloadState {
    /** What was asked of the server. */
    val request: InFlight

    data class InFlight(
        val batchId: String? = null,
        val trackedTransferKeys: Set<String> = emptySet(),
        val albumTitle: String,
        val artist: String,
        val albumId: String,
        val startedAtMs: Long = System.currentTimeMillis(),
        /** Whether files were sent for, so the transfers would list it. */
        val hasFiles: Boolean = false,
        /** The server has nothing more to say about it, so its files and the library tell. */
        val isSettled: Boolean = false,
    ) : AlbumDownloadState {
        override val request get() = this
    }

    data class NeedsManualChoice(
        val searchId: String,
        val candidates: List<FfiAcquireChoiceCandidate>,
        val reason: FfiManualReason,
        override val request: InFlight,
    ) : AlbumDownloadState

    data class Failed(
        val message: String,
        override val request: InFlight,
    ) : AlbumDownloadState
}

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

/**
 * Tracks the authoritative origin of the currently loaded playback queue so sleeve animations
 * never false-positive when an Album, Artist, or Track shares a name with a Mix (e.g. "Rainy Day",
 * "Morning", "Focus"), while still supporting external playback (e.g. Android Auto).
 */
sealed interface PlaybackOrigin {
    data class Mix(val slug: String, val playlistId: String? = null) : PlaybackOrigin
    data class Playlist(val playlistId: String, val sleeveSlug: String? = null) : PlaybackOrigin

    /** One of the quick moods of Play a Mood. */
    data class Mood(val presetId: String) : PlaybackOrigin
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
            // The queue can arrive before its label, which would then look like other music.
            val awaitsLabel = pendingDispatch.expectedSourceLabel != null && !labelMatches && !sourceLabelChanged
            return pendingDispatch.origin to pendingDispatch.takeIf { awaitsLabel }
        }
        val edited = !trackChanged && !sourceLabelChanged && prevPlayback.queueTrackIds == pendingDispatch.expectedQueueIds
        if (edited) return currentOrigin to pendingDispatch.copy(expectedQueueIds = newPlayback.queueTrackIds)
        // Unrelated external queue change arrived while a pending dispatch was waiting.
        if (queueChanged || sourceLabelChanged) {
            return PlaybackOrigin.UnknownExternal to null
        }
        return currentOrigin to pendingDispatch
    }

    // External queue or sourceLabel replacement (including sourceLabel becoming null) clears explicit origin.
    // Songs that come in, move or leave around the song that plays do not.
    if ((queueChanged && trackChanged) || sourceLabelChanged) {
        return PlaybackOrigin.UnknownExternal to null
    }

    return currentOrigin to pendingDispatch
}

internal fun resolveLoadedMixSlug(
    currentTrackId: String?,
    playbackOrigin: PlaybackOrigin,
    sourceLabel: String?,
    contextualMixes: List<ContextualMixUi>,
    playlists: List<FfiPlaylist>,
): String? {
    if (currentTrackId.isNullOrBlank()) return null

    return when (playbackOrigin) {
        is PlaybackOrigin.Mix -> normalizeMixSlug(playbackOrigin.slug)
        is PlaybackOrigin.Playlist -> {
            playbackOrigin.sleeveSlug?.trim()?.takeIf { it.isNotEmpty() }?.let(::normalizeMixSlug)
                ?: contextualMixes.ofPlaylist(playbackOrigin.playlistId)?.let { normalizeMixSlug(it.slug) }
                ?: playlists.firstOrNull { it.id == playbackOrigin.playlistId }
                    ?.let { pl -> resolvePlaylistSleeveSlug(slug = pl.slug, kind = pl.kind) }
        }
        is PlaybackOrigin.Mood, PlaybackOrigin.NonMix -> null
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

internal fun resolveLoadedPlaylistId(
    currentTrackId: String?,
    playbackOrigin: PlaybackOrigin,
    sourceLabel: String?,
    contextualMixes: List<ContextualMixUi>,
    playlists: List<FfiPlaylist>,
): String? {
    if (currentTrackId.isNullOrBlank()) return null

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
        is PlaybackOrigin.Mood, PlaybackOrigin.NonMix -> null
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

data class AppUiState(
    val isBooting: Boolean = true,
    val hasLoadedLibrarySnapshot: Boolean = false,
    val libraryOpenFailed: Boolean = false,
    val hasLoadedDiscoveryMeta: Boolean = false,
    val hasLoadedCultureProfile: Boolean = false,
    val isCompletingInitialSync: Boolean = false,
    /** Null when the library could not be asked. */
    val libraryStats: FfiLibraryStats? = null,
    /** The songs could not be brought over from the server, and nobody is trying again. */
    val librarySyncFailed: Boolean = false,
    /** The playlist link typed into the guide on Home. */
    val firstSongsLink: String = "",
    /** The guide was on Home when that was last drawn, so what is in it may keep it above the music. */
    val firstSongsStood: Boolean = false,
    /** Null while the server did not say. */
    val hasMusicFolder: Boolean? = null,
    val config: PersistedAppConfig = PersistedAppConfig(),
    val liveWeatherLocationEnabled: Boolean = false,
    /** The server keeps the covers of the catalog. Null while it did not say. */
    val keepsCovers: Boolean? = null,
    /** The server finds previews of songs that are not in the library. */
    val offersClips: Boolean = false,
    /** The button whose sign-in is being set up. */
    val connecting: SignInPlace? = null,
    val failedSignIn: FailedSignIn? = null,
    val selectedTab: AppTab = AppTab.HOME,
    val playback: MediaPlaybackUiState = MediaPlaybackUiState(),
    val playbackOrigin: PlaybackOrigin = PlaybackOrigin.UnknownExternal,
    /** Where the queue came from, for its songs that have no [playbackOrigin], like one that was added to it. */
    val queueOrigin: PlaybackOrigin = PlaybackOrigin.UnknownExternal,
    /** The quick moods by their names in the language of the app. */
    val moodNames: Map<String, String> = emptyMap(),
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
    val catalog: CatalogSearch = CatalogSearch(),
    val trackAcquireStates: Map<String, TrackAcquireState> = emptyMap(),
    val ownedRemoteTrackIds: Map<String, String> = emptyMap(),
    /** What the Transfers list says of the catalog songs on the screen, by [acquireTrackKey]. */
    val listedSongs: Map<String, FfiTransferState> = emptyMap(),
    /** The [albumDownloadKey] of each catalog album on the screen of which songs do not show. */
    val missedAlbums: Set<String> = emptySet(),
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
    val needsSignIn: Boolean = false,
    val signingBackIn: Boolean = false,
    val showQueueSheet: Boolean = false,
    val showConnectSheet: Boolean = false,
    val connectState: FfiConnectState? = null,
    val isConnectingConnectWs: Boolean = false,
    val controlledDeviceId: String? = null,
    /** The controlled device as it was last seen, while it cannot be reached. */
    val awayDevice: FfiConnectDevice? = null,
    /** The devices in the order in which the phone met them, for names that two of them have. */
    val knownDevices: List<KnownDevice> = emptyList(),
    val remoteTrackDetails: FfiTrack? = null,
    val remoteDiscoveryInfo: FfiDiscoveryTrack? = null,
    val remoteQueueTracks: List<FfiTrack> = emptyList(),
    val optimisticRemoteVolume: Float? = null,
    val optimisticRemoteMuted: Boolean? = null,
    val optimisticRemoteEndless: Boolean? = null,
    val showSettingsSheet: Boolean = false,
    val showTransfersSheet: Boolean = false,
    val transferSnapshot: FfiTransferSnapshot? = null,
    /** By the item of the kept import. */
    val matchPickers: Map<String, MatchPickerUiState> = emptyMap(),
    /** The items the server was asked to stop. */
    val stoppingTransfers: Set<String> = emptySet(),
    /** By item. */
    val transferRefusals: Map<String, TransferRefusal> = emptyMap(),
    val libraryImports: LibraryImportsUiState = LibraryImportsUiState(),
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
    val catalogPages: List<CatalogPage> = emptyList(),
    /** Whether the server has a folder for what Search downloads. */
    val folder: FolderCheck = FolderCheck.CHECKING,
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
    /** A removed song can finish playing here, but it no longer accepts decisions. */
    val droppedHere: String? = null,
    /** A song that is dropped for good while the controlled device still shows it. */
    val droppedThere: String? = null,
    /** Kept here or on another device. A player that has not heard of it still says that they wait. */
    val keptSongs: Set<String> = emptySet(),
    val saveQueue: SaveQueueUi? = null,
    val shareSheet: ShareSheetUiState? = null,
    val shareHistory: ShareHistoryUiState = ShareHistoryUiState(),
    val acceptShares: Boolean? = null,
    val libraryPreferencesLoading: Boolean = false,
    val acceptSharesSaving: Boolean = false,
    val libraryPreferencesError: String? = null,
    val lrclibWordTiming: Boolean? = null,
    val wordTimingSaving: Boolean = false,
    val wordTimingProblem: SettingNotSaved? = null,
    val sharedBatch: SharedBatchUiState = SharedBatchUiState(),
    val shareNotificationsEnabled: Boolean = true,
    val shareNotificationPreferenceLoaded: Boolean = false,
    val notice: UiNotice? = null,
    val offlineChange: OfflineChange? = null,
    val offlineQuestion: OfflineQuestion? = null,
    /** The folder with the saved music was moved, or Soulbeet may not read it any more. */
    val downloadFolderLost: Boolean = false,
) {
    val offlineShown: OfflineShown
        get() = when {
            offlineChange?.goingOnline == true -> OfflineShown.GOING_ONLINE
            config.offlineOnly -> OfflineShown.ON
            else -> OfflineShown.ONLINE
        }
    val nothingToPlayOffline: Boolean
        get() = offlineShown != OfflineShown.ONLINE && hasLoadedLibrarySnapshot && !isCompletingInitialSync &&
            offlineTrackIds.isEmpty()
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
            return st.snapshotOf(id)
        }
    val isRemoteControlling: Boolean
        get() = controlledDevice != null

    /** The mix that the music of this phone was started from, also while it is paused. */
    val loadedMixSlug: String?
        get() = if (isRemoteControlling) {
            null
        } else {
            resolveLoadedMixSlug(
                currentTrackId = playback.currentTrackId,
                playbackOrigin = startedFrom,
                sourceLabel = playback.sourceLabel,
                contextualMixes = contextualMixes,
                playlists = playlists,
            )
        }
    val activePlayingMixSlug: String?
        get() = if (playback.playsSong) loadedMixSlug else null
    val activePlayingPlaylistId: String?
        get() = if (isRemoteControlling || !playback.playsSong) {
            null
        } else {
            resolveLoadedPlaylistId(
                currentTrackId = playback.currentTrackId,
                playbackOrigin = startedFrom,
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
            val isSeasonal = discInfo?.isSeasonal == true || details?.leavesWithSeason == true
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
                // An older app says of a seasonal song too that it waits.
                isPendingDiscovery = !isSeasonal && (snap?.isPendingDiscovery ?: (discInfo != null)),
                isSeasonal = isSeasonal,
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
            albumDownloadStates.values.count { it is AlbumDownloadState.InFlight && !it.isSettled }
    /** Whether a folder import brings songs right now. */
    val isFolderArriving: Boolean
        get() = libraryImports.cards.any { it.status == FfiImportStatus.QUEUED || it.status == FfiImportStatus.RUNNING }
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
                it is AlbumDownloadState.InFlight && !it.isSettled &&
                    (it.batchId == null || it.batchId !in activeSnapshotBatches) &&
                    it.trackedTransferKeys.none { key -> key in activeSnapshotKeys }
            }
            return (snap?.activeCount?.toInt() ?: 0) + extraTracks + extraAlbums
        }

    internal val catalogStates by lazy(LazyThreadSafetyMode.PUBLICATION) { CatalogStates(this) }

    /** The catalog songs on the screen. */
    internal val catalogSongs: List<FfiOnlineTrackMatch>
        get() = searchResults?.onlineTracks.orEmpty() + catalogPages.flatMap { page ->
            when (page) {
                is RemoteAlbumDetailUi ->
                    page.tracks.map { if (it.album.isBlank()) it.copy(album = page.album.title) else it }
                is RemoteArtistDetailUi -> page.detail?.topTracks.orEmpty()
                is RemoteSongDetailUi -> listOf(page.song)
            }
        }

    val needsAttentionTransfersCount: Int
        get() = (transferSnapshot?.needsAttentionCount?.toInt() ?: 0) + libraryImports.openSongs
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
    connect: SoulbeetConnectController? = null,
    internal var ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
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
    internal val connectController: SoulbeetConnectController =
        connect ?: soulbeetApp?.connectController ?: SoulbeetConnectController(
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

    /** Widget and notification controlled this device while the app was closed. The app goes on with it. */
    private val followedBefore = MutableStateFlow(connectController.controlled.followed)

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
    // Only the latest read can update the screens. It inherits any sync still to be applied.
    private class LibraryRead(val afterSync: Boolean = false)
    private val libraryRead = java.util.concurrent.atomic.AtomicReference(LibraryRead())
    private val localeChangeGen = java.util.concurrent.atomic.AtomicLong(0L)
    internal var localePreferenceJob: Job? = null
    private val signOut = soulbeetApp?.signOut ?: SignOut(appScope)
    private val sessions by lazy {
        soulbeetApp?.sessions ?: SessionRenewal(prefsStore, apiClient, { coreClientProvider() }, { signOut.isRunning })
    }
    internal var disconnectSessionJob: Job? = null

    /** What the listener decided is written down here. Signing out waits for it. */
    private val decisionScope =
        CoroutineScope(viewModelScope.coroutineContext + SupervisorJob(viewModelScope.coroutineContext.job))

    /** What runs as long as this screen. Everything else belongs to the account. */
    private val lasting: Set<Job>

    private val hiddenTriageIds = MutableStateFlow<Set<String>>(emptySet())

    /** Songs that are gone for good. A device that is away may still show them. */
    private val droppedSongs = MutableStateFlow<Set<String>>(emptySet())
    internal var mediaRepository: SoulbeetMediaRepository = SoulbeetMediaRepository.shared
    internal var coreClientProvider: () -> CoreClient? = { SoulbeetCoreProvider.getOrNull() }
    internal var queueCuts: QueueCuts = mediaBridge
    internal var createPlaylistRequest: suspend (PersistedAppConfig, String, List<String>) -> Result<String> =
        { config, name, songIds ->
            apiClient.createPlaylist(config = config, name = name, songIds = songIds).map { it.name }
        }
    internal var openCoreAction: suspend (PersistedAppConfig) -> CoreClient =
        { config ->
            SoulbeetCoreProvider.open(config.toFfiClientConfig(appContext), prefsStore.audioStorage) {
                SessionCoreClient(it, sessions)
            }
        }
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
    internal val libraryTracks = LibraryTracksController(
        viewModelScope,
        dispatcher = { ioDispatcher },
        coreProvider = { coreClientProvider() },
        state = _uiState,
        play = ::playLibraryTracks,
        sync = { triggerManualSync(aboveTracks = true) },
    )

    internal var clipClock: () -> Long = SystemClock::elapsedRealtime
    internal var clipMusic: ClipMusic = mediaBridge.clipMusic
    internal var clipSound: () -> ClipSound = lazy { ClipPlayer(appContext) }::value
    internal val clips = Clips(
        scope = viewModelScope,
        dispatcher = { ioDispatcher },
        core = { coreClientProvider() },
        sound = { clipSound() },
        music = { clipMusic },
        region = { phoneRegion(appContext) },
        clock = { clipClock() },
    )
    private val hasNoNetwork = MutableStateFlow(false)
    private val networkWatch = NetworkWatch(appContext, { hasNoNetwork.value = false }, onLost = { hasNoNetwork.value = true })

    /** What the listener does to the music, wherever it came from, ends a preview. */
    private fun cutClip() {
        viewModelScope.launch { clips.cut() }
    }

    /** Every start and every change of the queue passes here, on this phone or on a device it controls. */
    private val musicChosen: () -> Unit = {
        cutClip()
        if (_controlledDeviceId.value != null) deviceMusic.chosenFromHere(System.currentTimeMillis())
        closeMoveQuestion()
        otherMusicPlays()
    }
    private val musicChoices = java.util.concurrent.atomic.AtomicLong(0L)
    private val deviceMusic = DeviceMusic()

    private fun otherMusicPlays() {
        followedBefore.value = null
        libraryTracks.dropQueue()
        musicChoices.incrementAndGet()
        connectController.moves.forgetMove()
    }

    /** Compare two of them around a wait: once they differ, the listener has moved on meanwhile. */
    internal fun musicChoice(): Pair<Long, String?> = musicChoices.get() to _controlledDeviceId.value

    internal val discoveryMixEditor = DiscoveryMixEditor(
        viewModelScope,
        dispatcher = { ioDispatcher },
        coreProvider = { coreClientProvider() },
        online = { uiState.value.config.run { isConfigured && !offlineOnly } },
    )
    private val folderAnswer = FolderAnswer(viewModelScope) {
        val config = uiState.value.config
        if (config.isConfigured && !config.offlineOnly) apiClient.hasLibraryFolder(config).getOrNull() else null
    }
    private var localSearchJob: Job? = null
    private var remoteSearchJob: Job? = null
    private var askingForCovers: Job? = null
    private val localSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private val remoteSearchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var catalogPageTurn = 0L
    private val catalogPageJobs = HashMap<Long, Job>()
    private data class BufferedAutoDownloadEvent(
        val event: FfiAutoDownloadEvent,
        val receivedAtMs: Long,
    )

    private val albumDownloadJobs = ConcurrentHashMap<String, Job>()
    private val acquireRequestJobs = ConcurrentHashMap<String, Job>()
    /**
     * The songs this device asked the server for, by request, with their key in `trackAcquireStates`. What was
     * asked stays here until the server is done, whatever its files say in the meantime.
     */
    private val acquireRequests = ConcurrentHashMap<String, Pair<String, TrackAcquireState.InFlight>>()

    /** What waited for a source on the last list. */
    private var lastWaiting: List<FfiWaiting> = emptyList()

    /** The requests whose end was heard last. It can come before the server answered the request. */
    private val heardEnds = ArrayDeque<String>()

    /** Runs for each of them of which a live list shows nothing. */
    private val givesUp = ConcurrentHashMap<String, Job>()

    /** The list of the transfers after which the albums on their way were settled. */
    private var settledLists = 0u
    private val pendingAutoDownloadEvents = ConcurrentHashMap<String, MutableList<BufferedAutoDownloadEvent>>()
    private val pickNotices = PickNotices()
    val sourcePicks = SourcePicks(viewModelScope, notices = pickNotices) { of, songs ->
        _uiState.update { it.downloading(of, songs) }
    }
    val direct = DirectSearch(
        scope = viewModelScope,
        dispatcher = { ioDispatcher },
        core = { coreClientProvider() },
        isInFront = { _uiState.value.selectedTab == AppTab.SEARCH },
        canAsk = { !_uiState.value.config.offlineOnly },
        notices = pickNotices,
    )
    private val AppUiState.memberAccount: String?
        get() = if (showConnectSheet && config.isConfigured && !staysOffline && !config.offlineOnly && !needsSignIn) {
            config.account
        } else null

    internal val memberRemote = MemberRemote(viewModelScope, { ioDispatcher }) {
        val account = _uiState.value.memberAccount
        if (account == null || !SoulbeetApplication.isAppInForeground.value || signOut.isRunning) null
        else MemberConnection(coreClientProvider()?.takeUnless { it.isOfflineOnly() }, account)
    }
    val shareInbox = ShareInbox(
        scope = viewModelScope,
        context = appContext,
        io = { ioDispatcher },
        store = { shareNotificationStateStore },
        core = {
            val cfg = _uiState.value.config
            coreClientProvider()?.takeIf { cfg.isConfigured && !cfg.offlineOnly && !it.isOfflineOnly() }
        },
    )
    private var lastForegroundedAtMs: Long = System.currentTimeMillis()
    private var lastObservedDomainRefreshEpoch: Long = 0L
    private var lastObservedNotificationsRefreshEpoch: Long = 0L
    @Volatile
    internal var pendingShareRoute: IncomingRoute? = null
    private var pendingDeepLinkSaveJob: Job? = null
    private var sharedBatchJob: Job? = null
    private val sharedBatchGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var sharedBatchActionJob: Job? = null
    private val sharedBatchActionGen = java.util.concurrent.atomic.AtomicLong(0L)
    private var sharedBatchPollJob: Job? = null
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
    private val deviceReach = DeviceReach(viewModelScope, ::controlledDeviceIsLost, ::onConnectStateUpdated)
    private var remoteSnapshotReceivedWallMs: Long? = null
    private var lastRemoteSnapshotKey: String? = null
    private var optimisticRemoteSeek: Pair<Long, Long>? = null
    private val leftDevices = connectController.leftDevices

    /** The controlled device as it last was. The screen state can already be without it. */
    private var lastSeenDevice: FfiConnectDevice? = null
    internal var phoneQueueChecked = false
    private var automaticRemote = false
    private val musicMover = MusicMover(
        scope = viewModelScope,
        dispatcher = { ioDispatcher },
        core = { coreClientProvider() },
        moves = connectController.moves,
        phone = PhoneMoving(),
    )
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
        coreProvider = { coreClientProvider() },
        onNotice = { msg, isError -> showNotice(msg, isError = isError) },
        ioDispatcher = { ioDispatcher },
        beginSettingsRead = ::beginSettingsRead,
    )

    private val transferCleanupController = TransferCleanupController(
        scope = viewModelScope,
        readState = { _uiState.value },
        updateState = { transform -> _uiState.update(transform) },
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        session = sessionGen::get,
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
        session = sessionGen::get,
        text = ::savedLanguageString,
        onRefused = { reason -> showNotice(reason, isError = true) },
    )

    internal val offlineMode = OfflineMode(
        scope = viewModelScope,
        readState = { _uiState.value },
        updateState = { transform -> _uiState.update(transform) },
        moving = { connectController.moves.open.value },
        save = { setOfflineOnlyPrefAction(it) },
        applied = ::followOfflineOnly,
        reach = ::serverAnswers,
        onAnswer = { answered ->
            showNotice(
                savedLanguageString(if (answered) R.string.modal_offline_back_online else R.string.errors_server_unreachable),
                isError = !answered,
            )
        },
        onSaveFailed = { showNotice(savedLanguageString(R.string.modal_offline_not_saved), isError = true) },
    )

    /** Why something that only the server can do is refused. */
    private fun needsServer(cfg: PersistedAppConfig): String = savedLanguageString(
        if (cfg.offlineOnly) R.string.modal_offline_refused else MediaR.string.player_failed_no_server,
    )

    private val libraryImportController = LibraryImportController(
        scope = viewModelScope,
        prepare = { sessions.prepareCore(it) },
        readState = { _uiState.value },
        updateState = { transform -> _uiState.update(transform) },
        coreProvider = { SoulbeetCoreProvider.getOrNull() },
        text = { savedLanguageString(it) },
        onRefused = { reason -> showNotice(reason, isError = true) },
        onSolved = { song -> showNotice(savedLanguageString(solvedText(song), song.title)) },
    )
    val libraryImportActions: LibraryImportActions = libraryImportController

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
                recoveryAccount = _uiState.value.run { config.account.takeIf { signingBackIn } },
            )
        },
        readPendingFlow = { prefsStore.readPendingOidcFlow() },
        clearPendingFlow = { prefsStore.clearPendingOidcFlow() },
    )
    val oidcState: StateFlow<NativeOidcUiState> = nativeOidcController.state

    private val shareCaptureController = ShareCaptureController(apiClient = apiClient)
    val shareCaptureState: StateFlow<ShareCaptureUiState> = shareCaptureController.state
    internal val firstSongs = FirstSongsController(
        viewModelScope,
        dispatcher = { ioDispatcher },
        coreProvider = { coreClientProvider() },
        api = { apiClient },
        state = _uiState,
        sharing = shareCaptureController,
        sync = ::triggerManualSync,
    )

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

    // Playback and Connect can replay the phone queue and controlled device synchronously in init.
    @Volatile
    private var queueTracksById: Map<String, FfiTrack> = emptyMap()
    val decisions = SongDecisions(act = ::decide)

    private fun startObservers() {
        apiClient.sessions = sessions
        viewModelScope.launch {
            sessions.rejected.collect {
                _uiState.update { state -> state.copy(needsSignIn = sessions.needsSignIn(state.config)) }
            }
        }
        mediaBridge.onMusicChosen = musicChosen
        mediaBridge.onTouched = ::cutClip
        SoulbeetMediaRepository.shared.onMusicChosen = musicChosen
        mediaBridge.connect()
        viewModelScope.launch {
            folderAnswer.check.collect { check -> _uiState.update { it.copy(folder = check) } }
        }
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
            prefsStore.configFlow.collectLatest { stored ->
                val cfg = if (signOut.isRunning) stored.signedOut() else stored
                val prev = previousConfig
                previousConfig = cfg
                _uiState.update {
                    val changed = !cfg.sameSession(it.config)
                    it.copy(
                        config = if (localePreferenceJob?.isActive == true) {
                            cfg.copy(localePreference = it.config.localePreference)
                        } else cfg,
                        liveWeatherLocationEnabled = cfg.liveWeatherLocationEnabled,
                        needsSignIn = sessions.needsSignIn(cfg),
                        signingBackIn = it.signingBackIn && !changed,
                    )
                }
                vibeStudioController.onConnectionChanged(cfg)
                if (cfg.deviceId.isNotBlank() &&
                    (prev?.deviceId != cfg.deviceId || prev.followPlayingDevice != cfg.followPlayingDevice)
                ) {
                    _uiState.value.connectState?.let { onConnectStateUpdated(it) }
                }
                SoulbeetMediaRepository.shared.setOfflineOnly(cfg.offlineOnly)
                if (cfg.offlineOnly) followedBefore.value = null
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

        viewModelScope.launch {
            SoulbeetMediaRepository.shared.localeVersion.drop(1)
                .collect { transferImportController.languageChanged() }
        }
        viewModelScope.launch {
            SoulbeetMediaRepository.shared.localeVersion.collect {
                val names = defaultVibePresets().associate { mood ->
                    (mood.titleRes()?.let(::savedLanguageString) ?: mood.title).withoutSoftHyphens() to mood.id
                }
                _uiState.update { it.copy(moodNames = names) }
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
                if (localStarted) followedBefore.value = null
                if (_controlledDeviceId.value != null &&
                    (localStarted || (automaticRemote && pb.blocksAutomaticControl(prevState.config.followPlayingDevice)))
                ) {
                    setControlledDeviceInternal(null, clearDismissed = true)
                }

                val (nextOrigin, nextPending) = reconcilePlaybackOrigin(
                    currentOrigin = prevState.playbackOrigin,
                    pendingDispatch = pendingOriginDispatch,
                    prevPlayback = prev,
                    newPlayback = pb,
                )
                val nextQueueOrigin = when {
                    prev.currentTrackId == null ->
                        reconcilePlaybackOrigin(PlaybackOrigin.UnknownExternal, pressedWhileEmpty, prev, pb).first
                    pb.goesOnFrom(prev) -> prevState.startedFrom.takeIf { it != PlaybackOrigin.NonMix || pb.sourceLabel == prev.sourceLabel }
                        ?: PlaybackOrigin.UnknownExternal
                    trackChanged || pb.sourceLabel != prev.sourceLabel -> PlaybackOrigin.UnknownExternal
                    else -> prevState.queueOrigin
                }
                pressedWhileEmpty = if (pb.currentTrackId == null) pendingOriginDispatch ?: pressedWhileEmpty else null
                pendingOriginDispatch = nextPending
                if (nextOrigin != prevState.playbackOrigin || nextQueueOrigin != prevState.queueOrigin) {
                    _uiState.update { it.copy(playbackOrigin = nextOrigin, queueOrigin = nextQueueOrigin) }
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
                    // A heart that can still be undone comes back only once the store has it.
                    val canUndoHeart = undoHost.isOpen(heartKey(pb.currentTrackId.orEmpty()))
                    _uiState.update { state ->
                        val patched = if (decided) {
                            patchTrackAcrossUiState(
                                state = state, songId = pb.currentTrackId.orEmpty(),
                                starred = pb.isStarred.takeUnless { canUndoHeart }, rating = null, kept = true, dropped = false,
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
            SoulbeetMediaRepository.shared.skippedToSaved.collect { song ->
                showNotice(LocalizedContext.wrapSaved(appContext).getString(song.message, song.title))
            }
        }

        // Widget and notification show and control the same device as the player of the app.
        viewModelScope.launch {
            _uiState.map { shown ->
                shown.elsewhere?.let { device ->
                    Triple(
                        device,
                        shown.effectivePlayback.copy(positionMs = 0L),
                        RemoteVolume(shown.effectiveRemoteVolume, shown.effectiveRemoteMuted),
                    )
                }
            }
                .distinctUntilChanged()
                .combine(followedBefore) { there, before -> there to (before != null) }
                .filter { (there, waits) -> there != null || !waits }
                .collect { (there, _) ->
                    connectController.controlled.showOnScreen(there?.let { (device, playback, volume) -> playerOf(device, playback, volume) })
                }
        }
        viewModelScope.launch {
            connectController.controlled.words.filterNotNull().collect { words ->
                connectController.controlled.wordsShown()
                showNotice(words.message, words.isError)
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
            combine(
                _uiState.map { it.memberAccount }.distinctUntilChanged(),
                SoulbeetApplication.isAppInForeground,
                SoulbeetCoreProvider.clients,
            ) { _, _, _ -> Unit }.collect { memberRemote.sync() }
        }
        viewModelScope.launch {
            connectController.connectState.collect { st ->
                onConnectStateUpdated(st)
            }
        }
        viewModelScope.launch {
            connectController.moves.arrived.mapNotNull { it?.to }.collect { to ->
                setControlledDeviceInternal(to.deviceId, clearDismissed = true)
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
                .map { state ->
                    val albums = state.catalogPages.filterIsInstance<RemoteAlbumDetailUi>()
                    Triple(state.catalogSongs, albums, state.transferSnapshot?.groups)
                }
                .distinctUntilChanged()
                .collectLatest { (songs, albums, _) -> findOnTransfersList(songs, albums) }
        }
        viewModelScope.launch {
            connectController.libraryImports.collect { imports ->
                libraryImportController.update(imports, SystemClock.elapsedRealtime())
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
                    if (!_uiState.value.isBooting) shareInbox.reload()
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
                if (state.config.isConfigured) viewModelScope.launch { settleWaitingRemovals(state.config) }
            }
        }
        viewModelScope.launch {
            connectController.events.collect { event ->
                if (signOut.isRunning) return@collect
                when (event) {
                    is ConnectControllerEvent.SyncCompleted -> {
                        setFavoritesOutdated(false)
                        libraryTracks.synced()
                        refreshLibrarySnapshot(afterSync = true)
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
                        setControlledDeviceInternal(null, clearDismissed = false)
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
                if (!remote) return@collect
                undoHost.withdrawGroup(UNDO_QUEUE)
                clips.cut()
            }
        }
        viewModelScope.launch {
            // Music that waits moves to the speaker that was chosen for it. Without its speaker it waits for Play.
            SoulbeetMediaRepository.shared.playbackState.map { it.castName != null }.distinctUntilChanged()
                .collect { onSpeaker -> if (onSpeaker) clips.leave() else clips.cut() }
        }
        viewModelScope.launch {
            // A speaker can be told to play or to pause without this app.
            SoulbeetMediaRepository.shared.playbackState.map { it.playWhenReady }.distinctUntilChanged()
                .collect { plays -> if (plays == clips.holdsMusic) clips.cut() }
        }
        viewModelScope.launch {
            // The timer wants silence, also after a preview.
            var wasOn = false
            SoulbeetMediaRepository.shared.playbackState.map { it.sleepTimer.isActive }.distinctUntilChanged().collect { on ->
                if (wasOn && !on) clips.cut()
                wasOn = on
            }
        }
        networkWatch.start()
        viewModelScope.launch {
            combine(_uiState.map { it.config.offlineOnly }, hasNoNetwork) { chosen, forced -> chosen || forced }
                .distinctUntilChanged().collect(clips::setOffline)
        }
    }

    private fun boot() {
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
                    // The initializer can renew the session before the first online request.
                    snapshotCfg = prefsStore.getSnapshot()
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
                        shareInbox.reload()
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
        memberRemote.close()
        stopDiscoveryProgressPolling()
        sharedBatchJob?.cancel()
        sharedBatchPollJob?.cancel()
        shareController.cancelAll()
        pinOperationJobs.values.forEach { it.cancel() }
        pinOperationJobs.clear()
        remotePositionTickerJob?.cancel()
        remotePositionTickerJob = null
        sourcePicks.clear()
        direct.clear()
        clips.clear()
        networkWatch.stop()
        leaveRemovals(_uiState.value.config)
        linkDeviceController.close()
        connectController.goOnWithoutScreen()
        if (mediaBridge.onMusicChosen === musicChosen) {
            mediaBridge.onMusicChosen = null
            mediaBridge.onTouched = null
        }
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
            signOut.awaitEnd()
            val baseSnapshot = prefsStore.getSnapshot()
            val candidateConfig = baseSnapshot.copy(
                serverUrl = serverUrl,
                authKind = authKind,
                authToken = authToken,
                renewalToken = null,
                offlineOnly = baseSnapshot.isConfigured && baseSnapshot.offlineOnly,
                username = username,
                role = role.ifBlank { baseSnapshot.role },
                navidrome = preloadedNavidrome ?: baseSnapshot.navidrome,
            )

            if (baseSnapshot.isConfigured) {
                // A code or key may belong to a different listener. Never enter first-time
                // setup (which may delete a library) while recovering an existing login.
                if (!_uiState.value.signingBackIn || baseSnapshot.normalizedServerUrl() != candidateConfig.normalizedServerUrl()) {
                    throw SignInException(SignInFailure.Refused)
                }
                val next = candidateConfig.copy(username = username.ifBlank { apiClient.accountName(candidateConfig) })
                val oldId = sessionClaims(baseSnapshot.authToken)?.subject
                val newId = sessionClaims(next.authToken)?.subject
                if (next.username != baseSnapshot.username || (oldId != null && newId != oldId)) {
                    throw SignInException(when (place) {
                        SignInPlace.PAIRING -> SignInFailure.CodeRefused
                        SignInPlace.BROWSER -> SignInFailure.SsoDenied
                        else -> SignInFailure.Refused
                    })
                }
                check(sessions.replace(baseSnapshot, next))
                val core = coreClientProvider()
                devicePairingController.closeSheet()
                runCatching { nativeOidcController.giveUp() }
                val current = prefsStore.getSnapshot()
                _uiState.update {
                    it.copy(config = current, connecting = null, failedSignIn = null, needsSignIn = false, signingBackIn = false)
                }
                if (_uiState.value.showLyricsPanel) fetchCurrentTrackLyrics()
                val pending = interruptedRefresh
                interruptedRefresh = null
                if (core != null) {
                    connectWsIfOnline(core, current, force = true)
                    DiscoveryPlayWorker.recover(appContext, core)
                    if (pending == null) {
                        refreshBootstrapFromCore(core, backfillRole = true)
                        // A worker may have parked the outbox or a download while the user was away.
                        runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(appContext) }
                        runCatching { SoulbeetWorkScheduler.enqueueManualPins(appContext, onlyIfIdle = true) }
                    }
                }
                if (pending != null) refresh(pending)
                return
            }

            val localeGenBefore = localeChangeGen.get()
            var fetchedBootstrap = false
            var resolvedRoleFromBoot = role
            val (core, resolvedUserFromBoot, resolvedNavidrome) = withContext(Dispatchers.IO) {
                // What waits belongs to the account it was made with. Signing out forgets the name.
                val isKnown = baseSnapshot.username.isNotBlank() &&
                    baseSnapshot.normalizedServerUrl() == candidateConfig.normalizedServerUrl()
                // A key does not say whose it is.
                val isSameAccount = isKnown &&
                    username.ifBlank { apiClient.accountName(candidateConfig) } == baseSnapshot.username
                SoulbeetCoreProvider.clear(closeExisting = true)
                check(isSameAccount || deleteCoreStore(appContext)) { "The library of another account is still here" }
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
            shareController.reset()
            followedBefore.value = null
            folderAnswer.forget()
            resetDiscoveryHistory()
            discoveryMixEditor.reset()
            stopDiscoveryProgressPolling()
            lastHandledTerminalProgressKey = null
            _uiState.update {
                it.copy(isCompletingInitialSync = true, libraryStats = null, firstSongsLink = "", firstSongsStood = false, hasMusicFolder = null)
            }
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

                val savedConfig = prefsStore.getSnapshot()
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
                _uiState.update { it.copy(isSyncing = false, librarySyncFailed = !syncSucceeded) }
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
                    shareInbox.reset()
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
                    shareInbox.reload()
                } else {
                    runCatching { cancelShareNotificationWorkAction() }
                }
                refreshEndlessSettingsFromCore(core, replay = true)
                connectWsIfOnline(core, savedConfig)
                checkFolder()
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

    /** From here on nothing of the account comes back. What is left to do ends without this screen as well. */
    fun disconnectSession() {
        if (!signOut.begin()) return
        val account = _uiState.value.run { config.copy(offlineOnly = staysOffline) }
        noteRemovals(account)
        val savedLink = pendingDeepLinkSaveJob
        leaveAccount()
        disconnectSessionJob = signOut.run(
            steps = { endAccount(account, savedLink) },
            ended = { unsent -> unsent?.let(::showNotice) },
        )
    }

    /** First whatever could still bring music, then the music. A decision that is being written down goes on. */
    private fun leaveAccount() {
        clips.clear()
        interruptedRefresh = null
        memberRemote.close()
        sessionGen.incrementAndGet()
        SoulbeetCoreProvider.getOrNull()?.let { core ->
            runCatching { core.setWeatherCoordinates(null, null) }
        }
        SoulbeetCoreProvider.markUnconfigured()
        connectController.leaveAccount()
        setControlledDeviceInternal(null, clearDismissed = true)
        viewModelScope.coroutineContext.job.children.filter { it !in lasting }.forEach { it.cancel() }

        linkDeviceController.close()
        folderAnswer.forget()
        resetDiscoveryHistory()
        discoveryMixEditor.reset()
        localeChangeGen.incrementAndGet()
        offlineMode.reset()
        localSearchGen.incrementAndGet()
        remoteSearchGen.incrementAndGet()
        closeCatalogPages()
        albumDownloadJobs.clear()
        acquireRequestJobs.clear()
        acquireRequests.clear()
        lastWaiting = emptyList()
        givesUp.clear()
        pendingAutoDownloadEvents.clear()
        sourcePicks.clear()
        direct.clear()
        lastObservedDomainRefreshEpoch = 0L
        lastObservedNotificationsRefreshEpoch = 0L
        pendingShareRoute = null
        pendingDeepLinkSaveJob = null
        shareInbox.reset()
        sharedBatchGen.incrementAndGet()
        sharedBatchActionGen.incrementAndGet()
        containerDetailGeneration.incrementAndGet()
        mixDetailGen.incrementAndGet()
        albumGuardPreviewGen.incrementAndGet()
        runningAlbumDeletions.clear()
        libraryTracks.reset()
        libraryRead.set(LibraryRead())
        discoverRefreshGen.incrementAndGet()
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
        steerJobGen.incrementAndGet()
        lastDiscoveryConfigKey = null
        lyricsFetchSeq++
        activeTrackDetailsGen.incrementAndGet()
        pinOperationJobs.clear()
        pinLabels.clear()
        ManualPinDownloads.clear()
        shareController.reset()
        pendingOriginDispatch = null
        pressedWhileEmpty = null
        // One star that waits for Undo could delete a file, so it is not among what is sent now.
        oneStarRatings.forgetAll()
        oneStarController.forget()
        mediaRepository.setPendingDropTrackIds(emptySet())
        shareCaptureController.forget()
        vibeStudioController.resetForLogout()
        stopMusic()
        clearScreens()
    }

    private suspend fun endAccount(account: PersistedAppConfig, savedLink: Job?): String? {
        val lastChanges = handOverRemovals()
        runCatching { prefsStore.beginSignOut() }
        // The app may still be opening the library.
        withTimeoutOrNull(SignOut.STEP_LIMIT_MS) { SoulbeetCoreProvider.initializeOrNull() }
        val core = SoulbeetCoreProvider.getOrNull()
        withTimeoutOrNull(SignOut.STEP_LIMIT_MS) {
            runCatching { core?.disconnectWs() }
            runCatching { core?.disconnectTransfersWs() }
        }
        val unsent = endRemovals(account, lastChanges)
        decisionScope.coroutineContext.job.cancelChildren()
        SoulbeetCoreProvider.clear(markUnconfigured = true)
        // The service played from that library until now.
        stopMusic()
        withContext(ioDispatcher) {
            withTimeoutOrNull(SignOut.STEP_LIMIT_MS) {
                runCatching { core?.setSoulbeetAuth(org.soulbeet.core.FfiSoulbeetAuth.None) }
                runCatching { core?.shutdown() }
            }
            runCatching { core?.close() }
        }
        // A code may still be on its way. Revocation needs the session we are about to end.
        withTimeoutOrNull(SignOut.STEP_LIMIT_MS) { linkDeviceController.awaitClosed() }
        sessions.forget()
        val leaving = runCatching { prefsStore.leavingAccount() }.getOrNull()
        signOut.tellServer(apiClient, leaving?.takeIf { it.isConfigured && it.account == account.account } ?: account)
        savedLink?.join()
        forgetAccount(appContext, prefsStore, shareNotificationStateStore, ioDispatcher) { cancelShareNotificationWorkAction() }
        connectController.accountLeft()
        libraryRead.set(LibraryRead())
        clearScreens()
        return unsent
    }

    private fun stopMusic() {
        mediaBridge.cancelSleepTimer()
        mediaBridge.stopAndClear()
        SoulbeetMediaRepository.shared.clearActiveTrack()
    }

    /** What the next sign-in has already shown stays. */
    private fun clearScreens() {
        pendingImportedTitles.clear()
        hiddenTriageIds.value = emptySet()
        droppedSongs.value = emptySet()
        queueTracksById = emptyMap()
        decisions.endAll()
        _uiState.update {
            AppUiState(
                isBooting = false,
                config = it.config.signedOut(),
                moodNames = it.moodNames,
                liveWeatherLocationEnabled = it.config.liveWeatherLocationEnabled,
                shareNotificationsEnabled = it.shareNotificationsEnabled,
                shareNotificationPreferenceLoaded = it.shareNotificationPreferenceLoaded,
                connecting = it.connecting,
                failedSignIn = it.failedSignIn,
            )
        }
    }

    // =========================================================================
    // Navigation & Global Controls
    // =========================================================================

    /**
     * The folder may have been set up on the website meanwhile, so every way back to Search and every page of
     * the catalog asks again, whatever is below it.
     */
    fun checkFolder() {
        val state = _uiState.value
        val isCatalogOpen = state.selectedTab == AppTab.SEARCH || state.catalogPages.isNotEmpty()
        if (isCatalogOpen && state.config.isConfigured && !state.config.offlineOnly) {
            folderAnswer.ask()
        }
    }

    fun selectTab(tab: AppTab) {
        if (tab == AppTab.HOME) refreshResume()
        offlineMode.forgetFailure()
        // The guide on Home stands anew there after another tab.
        _uiState.update { it.copy(selectedTab = tab, firstSongsStood = it.firstSongsStood && it.selectedTab == tab) }
        checkFolder()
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

    /** The one way to turn Offline only on or off, see [OfflineMode]. */
    fun setOfflineOnly(on: Boolean, inPlace: Boolean = false): Job = offlineMode.set(on, inPlace)

    private suspend fun followOfflineOnly(next: Boolean) {
        clips.leave()
        musicChosen()
        if (next) {
            remoteSearchJob?.cancel()
            remoteSearchGen.incrementAndGet()
            closeCatalogPages()
            albumDownloadJobs.values.forEach { it.cancel() }
            albumDownloadJobs.clear()
            acquireRequestJobs.values.forEach { it.cancel() }
            acquireRequestJobs.clear()
            acquireRequests.clear()
            lastWaiting = emptyList()
            askedSources?.cancel()
            givesUp.values.forEach { it.cancel() }
            givesUp.clear()
            pendingAutoDownloadEvents.clear()
            sourcePicks.clear()
            direct.goOffline()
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
            shareInbox.hideCard()
            sharedBatchPollJob?.cancel()
            sharedBatchPollJob = null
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
                hasLoadedCultureProfile = next || state.cultureProfile != null,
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
                libraryImports = if (next) LibraryImportsUiState() else state.libraryImports,
                matchPickers = if (next) emptyMap() else state.matchPickers,
                stoppingTransfers = if (next) emptySet() else state.stoppingTransfers,
                transferRefusals = if (next) emptyMap() else state.transferRefusals,
                discardReview = if (next) null else state.discardReview,
                catalog = if (next) CatalogSearch() else state.catalog,
                trackAcquireStates = if (next) emptyMap() else state.trackAcquireStates,
                albumDownloadStates = if (next) emptyMap() else state.albumDownloadStates,
                sharedBatch = if (next) state.sharedBatch.copy(indexingPollActive = false) else state.sharedBatch,
            )
        }
        val core = coreClientProvider()
        core?.setOfflineOnly(next)
        // When returning to an open sheet, onReturnOnline reads these settings together.
        val readOnReturn = !next && core != null && _uiState.value.showSettingsSheet
        if (!readOnReturn) oneStarController.load()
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
                shareInbox.reload()
                shareController.onReturnOnline()
            }
        }

        if (!next) {
            refreshResume()
            checkFolder()
        }
        if (next) discoveryMixEditor.invalidate()
        if (!readOnReturn && _uiState.value.showSettingsSheet) refreshDiscoveryHistory()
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
        if (next) checkDownloadFolder()
    }

    /** Null when nothing can be said about the connection, such as without a Soulbeet server. */
    private suspend fun serverAnswers(): Boolean? {
        val core = coreClientProvider() ?: return null
        return try {
            withTimeout(SERVER_ANSWER_MS) { core.fetchBootstrap() }?.let { true }
        } catch (_: TimeoutCancellationException) {
            false
        } catch (e: CancellationException) {
            throw e
        } catch (_: SessionSignInRequired) {
            null
        } catch (e: Exception) {
            // It answered, and signing in again has a place of its own.
            if (e is FfiException.ServerHttp && e.status.toInt() in 400..499) null else false
        }
    }

    fun toggleOledMode(enabled: Boolean) {
        viewModelScope.launch { prefsStore.setOledMode(enabled) }
    }

    fun setFollowPlayingDevice(enabled: Boolean) {
        viewModelScope.launch { prefsStore.setFollowPlayingDevice(enabled) }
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
        _uiState.update { it.copy(keepsCovers = boot.catalogCovers, offersClips = boot.clips) }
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
        if (boot.navidrome != null) SoulbeetMediaRepository.shared.forgetFailure(PlaybackFailure.NO_SERVER)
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

    private suspend fun checkDownloadFolder() {
        val saved = _uiState.value.config.downloadTreeUri
        val lost = saved != null && !withContext(ioDispatcher) {
            DeviceAudioStorage.canWrite(appContext.contentResolver, Uri.parse(saved))
        }
        if (saved != _uiState.value.config.downloadTreeUri) return
        _uiState.update { it.copy(downloadFolderLost = lost) }
        val saidInLibrary = _uiState.value.run { selectedTab == AppTab.LIBRARY && nothingToPlayOffline }
        if (lost && !saidInLibrary) {
            showNotice(savedLanguageString(R.string.modal_offline_folder_notice), isError = true)
        }
    }

    fun setDownloadFolder(tree: Uri?) {
        viewModelScope.launch {
            try {
                withContext(ioDispatcher) { prefsStore.setDownloadFolder(tree) }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                showNotice(savedLanguageString(R.string.android_settings_folder_refused), isError = true)
                return@launch
            }
            _uiState.update { it.copy(downloadFolderLost = false) }
            showNotice(
                savedLanguageString(
                    if (tree == null) R.string.android_settings_folder_default else R.string.android_settings_folder_saved,
                ),
            )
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

    /** The library GET also updates the core's history policy and one-star deletion switch. */
    private fun beginSettingsRead(core: CoreClient): (Boolean) -> Unit {
        val finishOneStar = oneStarController.beginRead(core)
        val current = _discoveryHistory.value
        if (current.saving) {
            historyRefreshPending = true
            return { finishOneStar?.invoke() }
        }
        historyJob?.cancel()
        historyJob = null
        _discoveryHistory.value = current.copy(loading = true, failed = false)
        return { success ->
            finishOneStar?.invoke()
            // A standalone history read or write that started later owns the policy.
            if (historyJob == null) {
                val policy = core.discoveryHistorySync()
                _discoveryHistory.value = DiscoveryHistoryState(policy, loading = false, failed = !success)
                mediaRepository.onDiscoveryHistoryChanged(policy)
            }
        }
    }

    private fun refreshAccountSettings() {
        if (_uiState.value.showSettingsSheet) loadLibraryPreferences() else oneStarController.load()
    }

    fun setShowSettingsSheet(show: Boolean) {
        if (!show) {
            discoveryMixEditor.invalidate()
            checkFolder()
        }
        val core = coreClientProvider()
        val online = show && core != null && !core.isOfflineOnly() &&
            _uiState.value.config.run { isConfigured && !offlineOnly }
        _uiState.update { state ->
            val willLoadPreferences = online && !state.acceptSharesSaving && !state.wordTimingSaving
            state.copy(
                showSettingsSheet = show,
                settingsAtOneStar = false,
                oneStar = state.oneStar.copy(refused = null),
                downloadSettingsError = null,
                showChangePasswordDialog = if (show) state.showChangePasswordDialog else false,
                passwordChangeError = if (show) state.passwordChangeError else null,
                libraryPreferencesLoading = if (willLoadPreferences) true else state.libraryPreferencesLoading,
                libraryPreferencesError = if (willLoadPreferences) null else state.libraryPreferencesError,
            )
        }
        if (show) {
            if (online) {
                loadLibraryPreferences()
            } else {
                refreshDiscoveryHistory()
                oneStarController.load()
            }
            viewModelScope.launch { refreshOutboxAndCacheStats() }
            if (core != null) {
                refreshEndlessSettingsFromCore(core)
            }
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
        if (!show) transferImportController.closeAll()
        _uiState.update { it.copy(showTransfersSheet = show) }
        transferCleanupController.forgetLooks()
        if (show) askForTransfers()
    }

    /** Until the list came or the attempt failed. */
    suspend fun reconnectTransfers() {
        askForTransfers()?.join()
    }

    private fun askForTransfers(): Job? = SoulbeetCoreProvider.getOrNull()?.let { core ->
        connectController.launchTransfersWsDial(core, _uiState.value.config)
    }

    fun findTransferMatches(item: String) = transferImportController.findMatches(item)

    fun closeMatchPicker(item: String) = transferImportController.close(item)

    fun editMatchDraft(item: String, change: (MatchDraft) -> MatchDraft) = transferImportController.edit(item, change)

    fun resolveImportChoice(item: String, choice: FfiImportChoice) = transferImportController.import(item, choice)

    /** What the server recorded about a download. */
    suspend fun diagnoseTransfer(jobId: String): Result<FfiDiagnosis> = withContext(Dispatchers.IO) {
        runCatching { (SoulbeetCoreProvider.getOrNull() ?: throw FfiException.Offline("")).jobDiagnosis(jobId) }
    }

    fun stopTransfers(items: List<FfiTransferItem>) = transferCleanupController.stop(items)

    fun checkLibrary(items: List<String>) = transferCleanupController.checkLibrary(items)

    fun clearTransferHistory(items: List<String>) = transferCleanupController.clearHistory(items)

    fun dismissTransfers(items: List<String>) = transferCleanupController.dismiss(items)

    /** Shows the sources that were found for a song or an album of the Transfers list. */
    fun pickSource(waiting: FfiWaiting) = pickSource(waiting, waiting.key)

    /** Asks for [waiting] once more, without the sources that were found. It plays only what was asked for to play. */
    fun askAgain(waiting: FfiWaiting) {
        if (isHeldByOldList()) return
        when (val target = waiting.target) {
            is FfiPickTarget.Song -> {
                val plays = _uiState.value.choiceOf(waiting, waiting.key)?.second?.request?.plays != null
                getRemoteTrack(target.asMatch(waiting.nameKey), play = plays, again = true)
            }
            is FfiPickTarget.Album -> downloadRemoteAlbum(target.asMatch(waiting.nameKey), again = true)
            is FfiPickTarget.Words -> Unit
        }
    }

    /** Takes [waiting] off the list without a download. */
    fun dismissWaiting(waiting: FfiWaiting) {
        val core = coreClientProvider() ?: return
        viewModelScope.launch {
            try {
                withContext(ioDispatcher) { core.dismissWaiting(waiting.jobId) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                showNotice(localized(R.string.errors_try_again), isError = true)
            }
        }
    }

    private var askedSources: Job? = null

    /** A press while the sources are asked for asks nothing. */
    private fun pickSource(waiting: FfiWaiting, key: String) {
        val state = _uiState.value
        if (askedSources?.isActive == true || isCatalogClosed(state.config) || isHeldByOldList()) return
        val song = state.choiceOf(waiting, key)
        val album = state.albumDownloadStates[key] as? AlbumDownloadState.NeedsManualChoice
        val known = song?.second?.let { it.searchId to it.candidates } ?: album?.let { it.searchId to it.candidates }
        val show = { searchId: String, found: List<FfiAcquireChoiceCandidate> ->
            setShowTransfersSheet(false)
            val reason = album?.reason ?: FfiManualReason.NoConfidentMatch
            openDownloadOptions(SourcePickFor(song?.first ?: key, waiting.target, reason, searchId, found))
        }
        if (known != null && known.second.isNotEmpty()) return show(known.first, known.second)
        val core = coreClientProvider()
        if (core == null) {
            showNotice(localized(R.string.search_held_connecting), isError = true)
            return
        }
        val mySessionGen = sessionGen.get()
        askedSources = viewModelScope.launch {
            try {
                val found = withContext(ioDispatcher) { core.waitingSources(waiting.jobId) }
                if (sessionGen.get() != mySessionGen) return@launch
                // Without any it was answered on another device.
                if (found == null) {
                    showNotice(localized(R.string.search_reason_on_its_way, waiting.title))
                } else {
                    show(found.searchId, found.candidates)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (sessionGen.get() == mySessionGen) showNotice(localized(R.string.errors_try_again), isError = true)
            }
        }
    }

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
                runCatching { sessions.changePassword(core, currentPassword, newPassword) }
            }
            if (signOut.isRunning || coreClientProvider() !== core) return@launch
            res.fold(
                onSuccess = { updatedCfg ->
                    if (updatedCfg != null) connectWsIfOnline(core, updatedCfg, force = true)
                    _uiState.update {
                        it.copy(
                            showChangePasswordDialog = false,
                            passwordChangeInFlight = false,
                            passwordChangeError = null,
                        )
                    }
                    showNotice("Password updated")
                },
                onFailure = {
                    _uiState.update {
                        it.copy(
                            passwordChangeInFlight = false,
                            passwordChangeError = localized(R.string.errors_try_again),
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

    fun loadLibraryPreferences() = shareController.loadLibraryPreferences()

    fun setAcceptShares(enabled: Boolean) = shareController.setAcceptShares(enabled)

    fun setLrclibWordTiming(enabled: Boolean) = shareController.setLrclibWordTiming(enabled)

    fun setShareNotificationsEnabled(enabled: Boolean): Job {
        _uiState.update { it.copy(shareNotificationsEnabled = enabled) }
        if (!enabled) shareInbox.hideCard()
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
    // Shared music
    // =========================================================================

    fun openNotification(notification: FfiUserNotification) {
        val batchId = notification.sharePayload?.batchId ?: return
        openSharedBatch(batchId = batchId, notificationId = notification.id)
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

    fun openShareCard() {
        val card = shareInbox.state.value.card ?: return
        if (card.count > 1) shareInbox.open() else openNotification(card.last)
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
        shareInbox.arrived(
            notification,
            showCard = _uiState.value.shareNotificationPreferenceLoaded && _uiState.value.shareNotificationsEnabled,
        )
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

        shareInbox.close()
        shareInbox.hideCard()
        _uiState.update { state ->
            state.copy(
                addToPlaylist = null,
                sharedBatch = SharedBatchUiState(
                    isOpen = true,
                    batchId = cleanBatchId,
                    recipientUserId = recipientUserId,
                    isLoading = true,
                ),
            )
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
                shareInbox.opened(cleanBatchId, notificationId?.trim()?.takeIf { it.isNotEmpty() })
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
        if (_uiState.value.isRemoteControlling && !playsHereInstead()) {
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

    /** The Play button of a shared song, which also pauses it. */
    fun playSharedBatchTrack(track: FfiShareBatchTrack) {
        val songId = track.songId?.trim()?.takeIf { it.isNotEmpty() } ?: return
        if (track.status != FfiShareBatchTrackStatus.READY) return
        if (_uiState.value.holdsSong(songId)) {
            togglePlayPause()
            return
        }
        if (_uiState.value.isRemoteControlling && !playsHereInstead()) {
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
            shareInbox.close()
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
                IncomingRoute.OpenNotificationsInbox -> shareInbox.open()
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
            val needFetch = !state.needsSignIn && state.lyricsData == null &&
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
        if (!show) closeMoveQuestion()
        _uiState.update { it.copy(showConnectSheet = show) }
        memberRemote.sync()
        if (show) {
            reconnectConnect(force = false)
        }
    }

    fun onAppForegrounded() {
        clips.comeBack()
        if (_uiState.value.selectedTab == AppTab.HOME) refreshResume()
        checkFolder()
        mediaBridge.connect()
        val cfg = _uiState.value.config
        // The phone may have paused while the list of devices stayed the same.
        if (cfg.followPlayingDevice && _controlledDeviceId.value == null) {
            _uiState.value.connectState?.let(::onConnectStateUpdated)
        }
        reconnectConnect(force = false)
        if (cfg.offlineOnly && cfg.downloadTreeUri != null && !_uiState.value.showSettingsSheet) {
            viewModelScope.launch { checkDownloadFolder() }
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
            shareInbox.reload()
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
            if (force) showNotice(needsServer(cfg))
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
                    _uiState.update { it.copy(isConnectingConnectWs = false) }
                    return@launch
                }
                val liveState = withContext(Dispatchers.IO) { connectController.refreshConnectState(core) }
                val needConnectDial = force || liveState?.connected != true
                _uiState.update {
                    it.copy(

                        isConnectingConnectWs = if (needConnectDial) {
                            true
                        } else {
                            connectController.isConnectDialActive()
                        },
                    )
                }
                if (needConnectDial) {
                    handedOffConnectDial = true
                    launchConnectWsDial(core, force = force)
                }
                // An open connection may have died while the phone slept, which only asking shows.
                askForTransfers()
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

    /** A pull that could not start can continue after sign-in. Never replay a drain already attempted. */
    private data class Refresh(
        val forceFull: Boolean = false,
        val aboveTracks: Boolean = false,
        val asked: Boolean = true,
        val discovery: Boolean = false,
        val drain: Boolean = true,
    )

    private var interruptedRefresh: Refresh? = null

    fun refreshDiscoverNow() {
        val cfg = _uiState.value.config
        if (!cfg.isConfigured) return
        if (cfg.offlineOnly) {
            showNotice(needsServer(cfg))
            return
        }
        refresh(Refresh(discovery = true))
    }

    /** [aboveTracks] puts failures above Tracks. [isAsked] requests feedback for a manual refresh. */
    fun triggerManualSync(forceFull: Boolean = false, aboveTracks: Boolean = false, isAsked: Boolean = true) {
        refresh(Refresh(forceFull, aboveTracks, isAsked))
    }

    private fun refresh(request: Refresh) {
        if (request.discovery) {
            discoverRefreshJob?.cancel()
            val gen = discoverRefreshGen.incrementAndGet()
            _uiState.update { it.copy(isRefreshingDiscovery = true) }
            discoverRefreshJob = viewModelScope.launch {
                try {
                    runRefresh(request)
                } finally {
                    if (discoverRefreshGen.get() == gen) _uiState.update { it.copy(isRefreshingDiscovery = false) }
                }
            }
        } else {
            if (_uiState.value.isSyncing || manualSyncJob?.isActive == true) return
            val session = sessionGen.get()
            manualSyncJob = viewModelScope.launch {
                _uiState.update { it.copy(isSyncing = true, librarySyncFailed = false) }
                try {
                    runRefresh(request)
                } finally {
                    if (sessionGen.get() == session) _uiState.update { it.copy(isSyncing = false) }
                }
            }
        }
    }

    private suspend fun runRefresh(request: Refresh) {
        val session = sessionGen.get()
        var resume = request
        try {
            val current = coreClientProvider()
            val core = current ?: withContext(ioDispatcher) { SoulbeetCoreProvider.awaitOrNull() }
            if (sessionGen.get() != session) return
            if (core == null) {
                _uiState.update { it.copy(libraryOpenFailed = true) }
                return
            }
            if (current == null || _uiState.value.libraryOpenFailed) {
                attachCoreListener(core)
                refreshLibrarySnapshot()
            }
            if (core.isOfflineOnly() || _uiState.value.staysOffline) {
                showNotice(localized(R.string.android_library_refresh_offline))
                return
            }
            if (!request.discovery) libraryTracks.syncStarted()
            // Check before starting any parallel metadata reads or handing edits to the native outbox.
            val config = _uiState.value.config
            if (config.isConfigured) sessions.prepareCore(core, config, manual = request.asked)
            if (sessionGen.get() != session) return
            if (request.discovery) refreshRemoteDiscoveryData()
            pushWeatherCoordinatesToCore(core, _uiState.value.config)
            val localeGenBefore = localeChangeGen.get()
            resume = request.copy(drain = false)
            withContext(ioDispatcher) {
                if (request.drain) SoulbeetWorkScheduler.drainOutbox(appContext, core)
                SoulbeetWorkScheduler.syncLibrary(appContext, core, request.forceFull)
            }
            if (sessionGen.get() != session) return
            libraryTracks.synced()
            reconcileLocaleFromCore(core, localeGenBefore)
            setFavoritesOutdated(false)
            refreshLibrarySnapshot()
            if (request.discovery) {
                discoveryMetaJob?.join()
            } else {
                refreshResume()
                refreshRemoteDiscoveryData()
                warmCoverArtInBackground(core)
                if (request.asked) showNotice(localized(R.string.android_library_refresh_done))
            }
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (err: Exception) {
            if (sessionGen.get() != session) return
            if (sessions.needsSignIn(_uiState.value.config)) {
                if (request.asked) interruptedRefresh = resume
                _uiState.update { it.copy(needsSignIn = true, librarySyncFailed = false) }
                return
            }
            android.util.Log.w("SoulbeetSync", "Library refresh failed (${err.javaClass.simpleName})")
            if (!request.discovery) {
                _uiState.update { it.copy(librarySyncFailed = true) }
                setFavoritesOutdated(true)
                if (libraryTracks.syncFailed() && request.aboveTracks) return
            }
            showNotice(localized(R.string.android_library_refresh_failed), isError = true)
        }
    }

    /** Takes in what the server has just added, which a sync that already runs can have missed. */
    private suspend fun syncAddedMusic() {
        val session = sessionGen.get()
        while (manualSyncJob?.isActive == true || _uiState.value.isSyncing) {
            manualSyncJob?.join()
            _uiState.first { !it.isSyncing }
        }
        if (sessionGen.get() == session) triggerManualSync(isAsked = false)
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
        if (_uiState.value.isRemoteControlling && !playsHereInstead()) {
            if (!saysDeviceIsAway()) showNotice(savedLanguageString(R.string.android_radio_only_here))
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

    private var laterPairingLink: String? = null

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
                    signOut.awaitEnd()
                    val cfg = if (_uiState.value.isBooting) prefsStore.getSnapshot() else _uiState.value.config
                    if (alreadySignedIn(cfg)) {
                        val name = cfg.username.ifBlank { savedLanguageString(R.string.android_settings_connected_account) }
                        // Until then only the logo is drawn.
                        _uiState.first { !it.isBooting }
                        showNotice(savedLanguageString(R.string.android_qr_already_signed_in, name), isError = true)
                    } else if (pairingState.value.isRedeeming) {
                        laterPairingLink = route.rawUri
                    } else {
                        devicePairingController.openSheet()
                        onQrScanned(route.rawUri)
                    }
                }
            }

            is IncomingRoute.OidcCallback -> {
                viewModelScope.launch {
                    val saved = prefsStore.getSnapshot()
                    if (isSigningIn()) return@launch
                    if (alreadySignedIn(saved)) {
                        // Android may have reclaimed the app while the browser was open.
                        val flow = nativeOidcController.pendingRecovery() ?: return@launch
                        if (flow.recoveryAccount != saved.account || flow.serverUrl != saved.normalizedServerUrl() ||
                            !NativeOidcController.constantTimeEquals(flow.clientState, route.state.orEmpty())
                        ) return@launch
                        val state = _uiState.first { !it.isBooting }
                        if (!state.config.sameSession(saved) || isSigningIn()) return@launch
                        _uiState.update { it.copy(needsSignIn = true, signingBackIn = true) }
                    }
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
                    shareInbox.open()
                }
            }
        }
    }

    fun onActivityResumed() {
        nativeOidcController.onResumedWithoutCallback()
    }

    fun openQrScanner() = devicePairingController.openSheet()

    fun dismissQrScanner() {
        laterPairingLink = null
        devicePairingController.closeSheet()
    }

    private fun alreadySignedIn(config: PersistedAppConfig = _uiState.value.config) =
        config.isConfigured && !_uiState.value.signingBackIn

    fun onQrScanned(rawPayload: String) = pair {
        val state = _uiState.value
        handleScannedQrPayload(rawPayload, deviceName = it, expectedServer = state.config.normalizedServerUrl().takeIf { state.signingBackIn })
    }

    fun confirmCleartextQrRedemption() = pair { confirmCleartextRedemption(it) }

    fun dismissCleartextQrRedemption() = devicePairingController.dismissCleartextConfirm()

    fun redeemManualPairingCode(serverUrl: String, manualCode: String) =
        pair { redeemManualCode(serverUrl, manualCode, deviceName = it) }

    /** Signs in with the code [send] sends for the device's name, unless another sign-in is running. */
    private fun pair(send: suspend DevicePairingController.(String) -> Result<Pair<String, NativeAuthExchangeResult>>?) {
        viewModelScope.launch {
            val saved = prefsStore.getSnapshot()
            // The sheet already tells about a code on its way.
            if (alreadySignedIn(saved) || pairingState.value.isRedeeming) return@launch
            if (isSigningIn()) {
                devicePairingController.refuseWhileBusy()
                return@launch
            }
            devicePairingController.send(saved.deviceName)?.onSuccess { (serverUrl, exchange) ->
                finishNativeAuthExchange(SignInPlace.PAIRING, serverUrl, exchange)
            }
            sendLaterPairingLink()
        }
    }

    /** A link opened while a code was on its way is sent if that one signed nobody in. */
    private fun sendLaterPairingLink() {
        val link = laterPairingLink ?: return
        if (pairingState.value.isRedeeming) return
        laterPairingLink = null
        if (isSigningIn() || alreadySignedIn()) return
        devicePairingController.openSheet()
        onQrScanned(link)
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
        if (isSigningIn() || alreadySignedIn()) return
        signInFailed(SignInPlace.BROWSER, SignInFailure.of(error))
    }

    private suspend fun finishNativeAuthExchange(
        place: SignInPlace,
        serverUrl: String,
        exchange: NativeAuthExchangeResult,
    ) {
        // The listener is signing in or did so another way since.
        if (_uiState.value.connecting != null || alreadySignedIn()) {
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

    fun playSharedTrackNow(track: ResolvedShareUrlUi.Track) = askForShared(track, play = true)

    fun addSharedTrackToLibrary(track: ResolvedShareUrlUi.Track) = askForShared(track, play = false)

    /** Its sheet stays and says why when nothing came of the press. */
    private fun askForShared(track: ResolvedShareUrlUi.Track, play: Boolean) {
        viewModelScope.launch {
            val match = track.asMatch()
            val listed = askTransfersList(listOf(match))
            when (val answer = askForTrack(match, play, track.alreadyOwnedSongId?.takeIf(String::isNotBlank), listed)) {
                is TrackAnswer.Nothing -> shareCaptureController.refuse(track, answer.why)
                TrackAnswer.Opened -> shareCaptureController.dismiss()
                TrackAnswer.Asked -> {
                    shareCaptureController.dismiss()
                    if (play) showNotice(localized(R.string.android_share_getting_ready, track.title))
                }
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
            // Usually the sync that began when the import ended.
            manualSyncJob?.join()
            if (playlist() == null) {
                syncAddedMusic()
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

    /** Songs are read as soon as the listener is back online. */
    fun goOnlineForSongs() {
        if (!_uiState.value.config.offlineOnly) return
        viewModelScope.launch {
            setOfflineOnly(false).join()
            if (!_uiState.value.config.offlineOnly) triggerManualSync()
        }
    }

    /** The device has no browser that could open [address]. */
    fun showWebsiteAddress(address: String) {
        val resources = LocalizedContext.wrapSaved(appContext).resources
        showNotice(resources.getString(R.string.home_onboarding_website_unopened, address))
    }

    private fun importReviewedPlaylist() {
        val session = sessionGen.get()
        val link = shareCaptureState.value.rawText
        viewModelScope.launch {
            val username = _uiState.value.config.username
            val hasPlaylist = { name: String ->
                _uiState.value.playlists.any {
                    it.name == name && (it.owner.isNullOrBlank() || it.owner.equals(username, ignoreCase = true))
                }
            }
            val end = shareCaptureController.importSongs(_uiState.value.config, hasPlaylist) ?: return@launch
            if (sessionGen.get() != session) return@launch
            if (end.answer.isSuccess) {
                firstSongs.imported(link)
                launch { syncAddedMusic() }
            }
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

    /** The Play button of a mood. */
    fun quickPlayMoodPreset(preset: VibePresetUi) {
        if (_uiState.value.holdsMood(preset.id)) {
            togglePlayPause()
            return
        }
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
                    val origin = start.preset?.let { PlaybackOrigin.Mood(it.id) } ?: PlaybackOrigin.NonMix
                    playQueue(tracks = resolved, startIndex = 0, sourceLabel = title, origin = origin)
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

    /** The Play button of a Living Mix. */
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
        pressMix(target)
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

    /** A song of a mix for the player. What this phone knows of it goes first. */
    private fun ContextualMixTrackUi.toTrack(local: FfiTrack?): FfiTrack = when {
        local == null -> buildStubFfiTrack(
            id = songId,
            title = title,
            artist = artist,
            album = album,
            durationSecs = durationSecs ?: 0L,
            starred = starred,
            userRating = rating.toLong(),
        ).copy(isDiscovery = !owned, isSeasonal = seasonal)
        !owned && !local.isDiscovery && !local.starred -> local.copy(isDiscovery = true, isSeasonal = seasonal)
        else -> local
    }

    /** The server calls a song unowned until its import is done. What was kept here is not offered again. */
    private fun List<ContextualMixTrackUi>.toTracks(localById: Map<String, FfiTrack>): List<FfiTrack> =
        map { it.toTrack(localById[it.songId]) }.withKept(_uiState.value.keptSongs)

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

    /** What was pressed in an empty player. Its queue comes before its first song, and that ends [pendingOriginDispatch]. */
    private var pressedWhileEmpty: PendingOriginDispatch? = null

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

    /** The Play button of a song in the library part of Search. */
    fun pressSearchTrack(track: FfiTrack) {
        if (_uiState.value.holdsSong(track.id)) togglePlayPause() else playTrack(track, sourceLabel = "Search")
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
        if (currentState.isRemoteControlling && !playsHereInstead()) {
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
        if (targetId != null && _uiState.value.isRemoteControlling && !playsHereInstead()) {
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

    /** The Play button of the card of a mix. */
    fun pressMix(mix: ContextualMixUi) {
        if (_uiState.value.holdsMix(mix)) togglePlayPause() else playContextualMix(mix)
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
                val resolved = mixTracks.toTracks(localById)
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
        val repository = SoulbeetMediaRepository.shared
        fun waits() = repository.playbackState.value.run {
            !playWhenReady && currentTrackId == failed.currentTrackId && currentIndex == failed.currentIndex
        }
        val notice = repository.playbackState.value.notice as? PlaybackNotice.Failed ?: return
        if (_uiState.value.isRemoteControlling || !waits()) return
        when (action) {
            FailureAction.RETRY -> mediaBridge.play()
            FailureAction.GO_ONLINE -> {
                setOfflineOnly(false)
                viewModelScope.launch {
                    _uiState.first { it.offlineChange?.saving != true }
                    if (repository.playbackState.value.offlineOnly || !waits()) return@launch
                    // Elsewhere the switch only takes the reason away. Here it is part of one attempt.
                    repository.setNotice(notice)
                    mediaBridge.play()
                }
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
        val queueThere = _uiState.value.remoteQueueTracks
        if (queueThere.isNotEmpty() && playsHereInstead()) {
            playQueue(queueThere, safeIdx)
            return
        }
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
        if (_uiState.value.playback.castName != null) return mediaRepository.castVolume(volume)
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
        val playback = _uiState.value.playback
        if (playback.castName != null) return mediaRepository.castMute(!playback.castMuted)
        setRemoteMute(!_uiState.value.effectiveRemoteMuted)
    }

    private fun setRemoteMute(nextMuted: Boolean) {
        if (!_uiState.value.isRemoteControlling || saysDeviceIsAway()) return
        _uiState.update { it.copy(optimisticRemoteMuted = nextMuted) }
        sendRemoteCommand(FfiConnectCommand.SetMute(nextMuted))
    }

    fun startTrackRadio() {
        if (_uiState.value.isRemoteControlling) {
            val songThere = _uiState.value.remoteTrackDetails
            if (songThere != null && playsHereInstead()) {
                startTrackRadioForTrack(songThere)
                return
            }
            if (!saysDeviceIsAway()) showNotice(savedLanguageString(R.string.android_radio_only_here))
            return
        }
        val trackId = _uiState.value.playback.currentTrackId ?: return
        showNotice(savedLanguageString(R.string.android_starting_radio))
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
                val tracks = mixTracks.toTracks(localById)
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
        return Result.failure(IllegalStateException(savedLanguageString(R.string.android_mix_needs_server)))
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

    /** Every button, swipe and menu entry that decides about a song ends here. */
    private fun decide(song: DecisionSong, asked: SongDecision) {
        val state = _uiState.value
        val decision =
            if (asked == SongDecision.FAVORITE && song.isDiscovery) SongDecision.FAVORITE_AND_KEEP else asked
        if (decision != SongDecision.RADIO && state.waitsForDeviceOf(song.ids)) {
            if (!decisions.takes(song, decision) || saysDeviceIsAway()) return
        }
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
        if (decision.keeps && !state.isShownThere(known.trackId)) {
            state.removals.firstOrNull { it.mode == PendingDropMode.DropDiscovery && it.ids.any(known.ids::contains) }
                ?.let { undoHost.undo(it.undoKey) }
        }
        if (!decisions.takes(known, decision)) return
        // A widget or notification can still send the old button after the song has gone.
        if (decision != SongDecision.RADIO && _uiState.value.isDecisionOff(known)) return
        when (decision) {
            SongDecision.DROP -> when {
                !song.isDiscovery -> askToRemove(known)
                // A second press must not cut short the time to undo the first.
                decisions.begin(known, decision) ->
                    dropDiscoveryTrackWithUndo(known.trackId, known.title, known.discoveryTrackId)
            }
            SongDecision.REMOVE -> askToRemove(known)
            SongDecision.KEEP, SongDecision.FAVORITE_AND_KEEP, SongDecision.ADD_TO_LIBRARY -> keepPick(known, decision)
            SongDecision.FAVORITE -> toggleStarTrack(song.trackId, song.isStarred, joinsLibrary = song.isSeasonal)
            SongDecision.RADIO ->
                if (state.isRemoteControlling || song.trackId == state.playback.currentTrackId) startTrackRadio()
        }
    }

    /** Takes a Discovery or seasonal song into the library. Without a connection it counts all the same. */
    private fun keepPick(song: DecisionSong, decision: SongDecision) {
        val favorite = decision == SongDecision.FAVORITE_AND_KEEP
        if (!decisions.begin(song, decision)) return
        val before = _uiState.value
        hiddenTriageIds.update { it + song.ids }
        // What is being read right now is from before the decision.
        libraryRead.updateAndGet { LibraryRead(it.afterSync) }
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
        decisionScope.launch {
            val saved = if (press == null) save() else heartPresses.save(press, save)
            decisions.end(song)
            if (!saved) {
                hiddenTriageIds.update { it - song.ids }
                decisions.cameBack()
                _uiState.update {
                    restoreStarToggle(it, before, song.trackId, song.isStarred).copy(keptSongs = it.keptSongs - song.trackId)
                }
                showOnPlayer(song.trackId, song.isDiscovery, song.isStarred, song.isSeasonal)
                showNotice(notKeptText(LocalizedContext.wrapSaved(appContext), song.title, song.isSeasonal), isError = true)
                refreshLibrarySnapshot()
                return@launch
            }
            if (decision == SongDecision.ADD_TO_LIBRARY) {
                showConfirmation(savedLanguageString(R.string.android_added_to_library))
            }
            refreshLibrarySnapshot()
            hiddenTriageIds.update { it - song.ids }
        }
    }

    private fun notKeptText(words: Context, title: String, isSeasonal: Boolean): String {
        val text = if (isSeasonal) R.string.player_add_to_library_failed else R.string.player_keep_failed
        return words.getString(text, title, words.getString(R.string.errors_try_again))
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
        showOnPlayer(song.trackId, isPending = false, isStarred = song.isStarred || favorite, isSeasonal = false)
    }

    private fun showOnPlayer(songId: String, isPending: Boolean, isStarred: Boolean, isSeasonal: Boolean) {
        _uiState.update { state ->
            if (state.playback.currentTrackId != songId) return@update state
            state.copy(
                playback = state.playback.copy(isPendingDiscovery = isPending, isStarred = isStarred, isSeasonal = isSeasonal),
            )
        }
        _uiState.value.playback.takeIf { it.currentTrackId == songId }?.toTrackActionContext()?.let { shown ->
            mediaRepository.updateTrackContext(
                shown.copy(isPendingDiscovery = isPending, isStarred = isStarred, isSeasonal = isSeasonal),
            )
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
                onCommit = { if (there?.sent?.await() != false) commitDropMutation(action, accountOf(cfg)) },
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
            showNotReached(_uiState.value.deviceNames().of(there.device.deviceId, there.device.name))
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
        val api = if (signOut.isRunning) apiClient.forSignOut() else apiClient
        if (leavesOffline || !api.sendRemoval(cfg, action)) return
        waitingRemovals.forget(accountOf(cfg), action)
        if (action.leavesLists && action.trackId.isNotBlank()) {
            runCatching { coreClientProvider()?.deleteTracksLocal(listOf(action.trackId)) }
        }
    }

    /** Offline only is on or was just switched on. A press before that asks nothing of the server any more. */
    private val AppUiState.staysOffline: Boolean
        get() = if (offlineChange?.saving == true) offlineChange.on else config.offlineOnly

    @Volatile
    private var leavesOffline = false

    /** Sends what can still be undone and writes it down until that got through. */
    private fun leaveRemovals(cfg: PersistedAppConfig): Job {
        noteRemovals(cfg)
        return handOverRemovals()
    }

    private fun noteRemovals(cfg: PersistedAppConfig) {
        leavesOffline = _uiState.value.staysOffline
        _uiState.value.removals
            .filter { undoHost.isOpen(it.undoKey) }
            .forEach { waitingRemovals.remember(accountOf(cfg), it) }
    }

    private fun handOverRemovals(): Job = undoHost.leave().also { waitingRemovals.leaving = it }

    /**
     * Gives the server what is left while the sign-in still counts. The library of this device goes
     * with the session, so what does not get through is given up. Returns what the listener has to
     * hear about that.
     */
    private suspend fun endRemovals(cfg: PersistedAppConfig, leaving: Job): String? {
        val account = accountOf(cfg)
        val core = coreClientProvider()
        withTimeoutOrNull(UndoHost.LEAVE_LIMIT_MS) {
            // Every press is written down first.
            decisionScope.coroutineContext.job.children.toList().joinAll()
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
                val receipts = apiClient.forSignOut()
                doubtful.forEach { action ->
                    launch { receipts.hasSong(cfg, action.trackId)?.let { there[action] = it } }
                }
            }
        }
        val settled = noted.filter { it !in doubtful || there.containsKey(it) }
        settled.forEach { waitingRemovals.forget(account, it) }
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
            drops.forEach { commitDropMutation(it, account) }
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
        val message = if (action.mode == PendingDropMode.DropDiscovery && !action.isSeasonal && !inQueue) {
            R.string.undo_back_in_discover
        } else {
            R.string.undo_restored
        }
        showNotice(savedLanguageString(message, action.title))
    }

    fun undo(key: String) {
        undoHost.undo(key)
    }

    internal fun toggleStarTrack(
        trackId: String,
        currentlyStarred: Boolean,
        discoveryTrackId: String? = null,
        joinsLibrary: Boolean = false,
    ) {
        val nextStarred = !currentlyStarred
        // It replaces a press that can still be undone.
        undoHost.withdraw(heartKey(trackId))
        pressHeart(trackId, nextStarred) {
            val saved = saveHeart(trackId, nextStarred, discoveryTrackId)
            if (saved && nextStarred && joinsLibrary) {
                showConfirmation(savedLanguageString(R.string.player_favorited_and_added))
            }
            saved
        }
    }

    /** The heart of a song in Quick Play. A song that leaves the list with it can come back. */
    fun toggleQuickPlayHeart(track: FfiTrack) {
        if (heartWaitsForDevice(track.id)) return
        val leaves = track.starred &&
            showHeart(_uiState.value, track.id, starred = false).recentTracks.none { it.id == track.id }
        if (leaves) {
            takeOffFavorites(track)
        } else {
            toggleStarTrack(track.id, track.starred, joinsLibrary = track.leavesWithSeason)
        }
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
        decisionScope.launch {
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
        val shown = _uiState.value.playback
        showOnPlayer(trackId, !starred && shown.isPendingDiscovery, starred, !starred && shown.isSeasonal)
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
        val ratings = withContext(ioDispatcher) { runCatching { core.takeRefusedRatings() }.getOrDefault(emptyList()) }
        if (keeps.isEmpty() && hearts.isEmpty() && deletions.isEmpty() && ratings.isEmpty()) return@withLock false
        for (heart in hearts) {
            if (!heartPresses.waitsFor(heart.songId)) {
                _uiState.update { showHeart(it, heart.songId, !heart.starred) }
                showHeartInPlayer(heart.songId, !heart.starred)
            }
        }
        var picks = emptyList<FfiDiscoveryTrack>()
        if (keeps.isNotEmpty() || hearts.any { it.starred }) {
            // A song that its Keep or its heart was to keep waits for a decision again.
            picks = withContext(ioDispatcher) {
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
        for (song in ratings) {
            // One star that waits for Undo is newer.
            if (song.songId in oneStarRatings.waiting.value) continue
            showRating(song.songId, song.has.toInt())
            mediaRepository.applyCuration(FfiCurationPatch(song.songId, null, song.has, null, null))
        }
        // The server may know more, for example that the song is gone.
        if (keeps.isNotEmpty() || deletions.isNotEmpty()) scheduleCoreDomainSync()
        val words = LocalizedContext.wrapSaved(appContext)
        val notKept = when (keeps.size) {
            0 -> null
            1 -> keeps.single().let { keep ->
                notKeptText(words, keep.title, isSeasonal = picks.any { it.songId == keep.songId && it.isSeasonal })
            }
            else -> words.getString(R.string.player_decisions_failed)
        }
        val told = listOfNotNull(
            undeletedText(words, deletions),
            notKept,
            heartsBackText(words, hearts),
            unsentRatingsText(words, ratings),
        )
        showNotice(told.joinToString(" "), isError = true)
        true
    }

    /** The song waits for its decision again, or for the end of its season. Its heart and its stars stay. */
    private fun waitAgain(songId: String, discoveryTrackId: String?, picks: List<FfiDiscoveryTrack>) {
        val pick = picks.firstOrNull { it.songId == songId }
        hiddenTriageIds.update { it - setOfNotNull(songId, discoveryTrackId) }
        _uiState.update { state ->
            patchTrackAcrossUiState(
                state = state, songId = songId, starred = null, rating = null, kept = null, dropped = false,
                restoreDiscovery = true,
            ).copy(
                keptSongs = state.keptSongs - songId,
                remoteDiscoveryInfo = if (state.remoteTrackDetails?.id == songId) {
                    pick
                } else {
                    state.remoteDiscoveryInfo
                },
            )
        }
        val isSeasonal = pick?.isSeasonal == true
        showOnPlayer(songId, isPending = !isSeasonal, _uiState.value.playback.isStarred, isSeasonal)
    }

    /** The song returns to the queue it left, and the next start has nothing to tell about it. */
    private fun bringBackDeleted(songId: String) {
        mediaRepository.removePendingDropTrackId(songId)
        mediaRepository.songIsBack(songId)
        droppedSongs.update { it - songId }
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
        val isPick = playing != null && (playing.isPendingDiscovery || playing.isSeasonal ||
            _uiState.value.effectiveTrackDetails?.takeIf { it.id == trackId }?.isDiscovery == true)
        if (clamped == 1 && core != null && deletion != false && !isPick) {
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
        decisionScope.launch { saveRating(core, trackId, title, clamped, discoveryTrackId, press, before) }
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

    private fun askToRemove(song: DecisionSong) =
        if (song.isSeasonal) askToRemoveFromMix(song) else requestLibraryTrackRemoval(song.trackId, song.title, song.artist)

    /** A seasonal song is in no library, so there is nothing to check and it can go without a connection. */
    private fun askToRemoveFromMix(song: DecisionSong) {
        if (waitsForUndo(song.ids)) return
        songGuardPreviewJob?.cancel()
        val preview = DeleteGuardPreviewUi(
            songId = song.trackId,
            trackTitle = song.title,
            trackArtist = song.artist,
            isPendingDiscovery = true,
            discoveryTrackId = song.discoveryTrackId,
            canDelete = false,
            soleOwner = false,
            otherListeners = emptyList(),
            ownPlaylists = emptyList(),
            blockReason = null,
            isSeasonal = true,
        )
        _uiState.update { it.copy(songRemoval = SongRemovalUi(song.trackId, song.title, song.artist, preview)) }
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
                fallback(if (cfg.offlineOnly) R.string.modal_offline_refused else MediaR.string.player_failed_no_server)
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
            showNotice(needsServer(cfg), isError = true)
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
            showNotice(needsServer(cfg), isError = true)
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
        droppedSongs.update { it + deletedSongIds }
        val currentState = _uiState.value
        for (songId in deletedSongIds) {
            mediaRepository.songIsGone(songId)
            removeTrackFromQueueAction(songId)
        }
        if (currentState.isRemoteControlling) {
            currentState.removalsThere(deletedSongIds).forEach(remoteCommandSender)
            if (protectedSongIds.isNotEmpty() && currentState.controlledSnapshot?.songId in protectedSongIds) {
                remoteCommandSender(FfiConnectCommand.Next)
            }
        } else if (protectedSongIds.isNotEmpty() && currentState.playback.currentTrackId in protectedSongIds) {
            skipNextAction()
        }
    }

    fun confirmGuardedRemoval(preview: DeleteGuardPreviewUi) {
        _uiState.update { it.copy(songRemoval = null) }
        // The device can have gone since the question was asked.
        val asked = setOfNotNull(preview.songId, preview.discoveryTrackId)
        if (_uiState.value.waitsForDeviceOf(asked) && saysDeviceIsAway()) return
        removeWithUndo(
            PendingDropAction(
                trackId = preview.songId,
                title = preview.trackTitle,
                discoveryTrackId = preview.discoveryTrackId,
                mode = preview.toPendingDropMode(),
                isSeasonal = preview.isSeasonal,
            ),
        )
    }

    internal suspend fun commitDropMutation(
        action: PendingDropAction,
        account: String = accountOf(_uiState.value.config),
    ) {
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
            if (enqueued && action.leavesLists) droppedSongs.update { it + action.trackId }
            // From here the outbox keeps it, or it failed for good. The note of a deletion stays
            // until the server has answered.
            if (!isDeletion || (!enqueued && !isClosed)) waitingRemovals.forget(account, action)
            if (!enqueued) {
                bringBack(action)
                hiddenTriageIds.update { it - keysToRelease }
                decisions.cameBack()
            }
            if (enqueued && action.leavesLists && action.trackId.isNotBlank()) {
                mediaRepository.songIsGone(action.trackId)
                // It stands in the queue here when another device was controlled, or when the one
                // behind New picks came back meanwhile. A song that is only hidden stays there.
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
            showNotice(needsServer(cfg))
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
            showNotice(needsServer(cfg))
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
        direct.leave()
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
                    catalog = CatalogSearch(),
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
        direct.leave()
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
                    catalog = CatalogSearch(),
                )
            }
            return
        }
        viewModelScope.launch {
            try {
                prefsStore.addRecentSearch(trimmed)
            } catch (_: IOException) {
                // A failed history write must not interrupt the search.
            }
        }
        launchSplitSearch(
            query = trimmed,
            displayQuery = trimmed,
            localDelayMs = 0L,
            remoteDelayMs = 0L,
            isOfflineOnly = _uiState.value.config.offlineOnly,
        )
    }

    fun clearRecentSearches() {
        viewModelScope.launch {
            try {
                prefsStore.clearRecentSearches()
            } catch (_: IOException) {
                showNotice(savedLanguageString(R.string.settings_common_not_saved), isError = true)
            }
        }
    }

    fun setSearchFilter(filter: SearchFilter) {
        _uiState.update { it.copy(searchFilter = filter) }
    }

    /** Shows the Sources view with the words of Music, and what fits its filter. It asks nobody yet. */
    fun openSources() {
        val state = _uiState.value
        direct.open(
            words = state.searchQuery,
            scope = when (state.searchFilter) {
                SearchFilter.TRACKS -> FfiDirectScope.FILES
                SearchFilter.ALBUMS -> FfiDirectScope.FOLDERS
                SearchFilter.ALL, SearchFilter.ARTISTS -> null
            },
        )
    }

    fun searchSources() = direct.search()

    /** Music still has its words, rows and place. */
    fun closeSources() = direct.leave()

    fun searchDeepCatalogMusicBrainz() {
        val trimmed = _uiState.value.searchQuery.trim()
        if (trimmed.isEmpty()) return
        if (isHeldOffline()) return
        askCatalog(_uiState.value.catalog.begin(CatalogAsk(trimmed, MUSICBRAINZ)))
    }

    /** Puts the same words to the same catalog. */
    fun askCatalogAgain() {
        _uiState.value.catalog.again()?.let(::askCatalog)
    }

    fun askMusicBrainzInstead() {
        _uiState.value.catalog.askMusicBrainz()?.let(::askCatalog)
    }

    /** Puts the words to the usual catalog after MusicBrainz alone was asked. */
    fun askUsualCatalog() {
        val catalog = _uiState.value.catalog
        catalog.ask?.takeIf { !catalog.isRunning }?.let { askCatalog(catalog.begin(CatalogAsk(it.query))) }
    }

    /** What was on its way before has no place to land any more. */
    private fun askCatalog(next: CatalogSearch, delayMs: Long = 0L) {
        val ask = next.running ?: return
        remoteSearchJob?.cancel()
        val gen = remoteSearchGen.incrementAndGet()
        _uiState.update { it.copy(catalog = next) }
        askForCovers()
        remoteSearchJob = viewModelScope.launch {
            if (delayMs > 0L) delay(delayMs)
            runRemoteSearch(ask, gen)
        }
    }

    /** The server may not have said it, as after a start without a connection. */
    private fun askForCovers() {
        if (_uiState.value.keepsCovers != null || askingForCovers?.isActive == true) return
        val core = coreClientProvider() ?: return
        askingForCovers = viewModelScope.launch { refreshBootstrapFromCore(core) }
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
        remoteSearchGen.incrementAndGet()

        _uiState.update { state ->
            val prevResults = state.searchResults
            val prevQuery = prevResults?.query?.trim().orEmpty()
            val keepPreviousResults = prevResults != null && prevQuery.isNotEmpty() && (
                query.startsWith(prevQuery, ignoreCase = true) ||
                    prevQuery.startsWith(query, ignoreCase = true)
                )
            val nextResults = when {
                !keepPreviousResults -> null
                isOfflineOnly -> prevResults.withoutCatalog().copy(offlineOnly = true)
                else -> prevResults
            }
            state.copy(
                searchQuery = displayQuery ?: state.searchQuery,
                searchResults = nextResults,
                isSearching = true,
                catalog = if (isOfflineOnly) CatalogSearch() else state.catalog.begin(CatalogAsk(query)),
            )
        }

        localSearchJob = viewModelScope.launch {
            if (localDelayMs > 0L) delay(localDelayMs)
            runLocalSearch(query = query, gen = lGen, isOfflineOnly = isOfflineOnly)
        }

        if (!isOfflineOnly) askCatalog(_uiState.value.catalog, remoteDelayMs)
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
        if (localSearchGen.get() != gen) return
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

    /** Every part of the answer, then the whole. One that nobody took in time is passed over. */
    private fun partsOf(core: CoreClient, ask: CatalogAsk): Flow<FfiRemoteCatalogResults> = channelFlow {
        val more = object : CatalogSearchListener {
            override fun onPart(found: FfiRemoteCatalogResults) {
                trySend(found)
            }
        }
        send(core.searchRemote(query = ask.query, provider = ask.provider, limit = 20u, more = more))
    }.buffer(Channel.CONFLATED).flowOn(ioDispatcher)

    private suspend fun runRemoteSearch(ask: CatalogAsk, gen: Long) {
        try {
            val core = checkNotNull(coreClientProvider())
            partsOf(core, ask).collect { found ->
                awaitLibraryAnswer()
                val resolvedOwned = withContext(ioDispatcher) {
                    resolveOwnedRemoteTracks(core, found.tracks, _uiState.value.searchResults?.localTracks.orEmpty())
                }
                if (remoteSearchGen.get() != gen) return@collect
                _uiState.update { state ->
                    state.copy(
                        searchResults = mergeRemoteCatalogResults(
                            current = state.searchResults,
                            query = ask.query,
                            remote = found,
                        ),
                        ownedRemoteTrackIds = state.ownedRemoteTrackIds + resolvedOwned,
                        catalog = state.catalog.answered(found),
                    )
                }
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            awaitLibraryAnswer()
            if (remoteSearchGen.get() != gen) return
            _uiState.update { state ->
                val catalog = state.catalog.missed(catalogMiss(e, ask.query))
                state.copy(
                    catalog = catalog,
                    // Rows of other words go with them.
                    searchResults = when (catalog.tabs) {
                        null -> state.searchResults?.withoutCatalog()
                        else -> state.searchResults
                    },
                )
            }
        }
    }

    /** What the library has stands above the catalog, and would push it down if it came later. */
    private suspend fun awaitLibraryAnswer() {
        withTimeoutOrNull(LIBRARY_ANSWER_MS) { localSearchJob?.join() }
    }

    private fun openCatalogPage(page: (turn: Long) -> CatalogPage) {
        if (isHeldOffline()) return
        val opened = page(++catalogPageTurn)
        _uiState.update { it.copy(catalogPages = it.catalogPages + opened) }
        checkFolder()
        loadCatalogPage(opened)
    }

    /** Asks once more for what the page on top could not show, but not twice at once. */
    fun retryCatalogPage() {
        _uiState.value.catalogPages.lastOrNull()?.takeUnless { it.isLoading }?.let(::loadCatalogPage)
    }

    /** Back to what the page on top was opened from. */
    fun closeCatalogPage() {
        val closed = _uiState.value.catalogPages.lastOrNull() ?: return
        clips.forget(closed.turn)
        catalogPageJobs.remove(closed.turn)?.cancel()
        _uiState.update { state -> state.copy(catalogPages = state.catalogPages.filterNot { it.turn == closed.turn }) }
    }

    fun closeCatalogPages() {
        _uiState.value.catalogPages.forEach { clips.forget(it.turn) }
        catalogPageJobs.values.forEach { it.cancel() }
        catalogPageJobs.clear()
        _uiState.update { it.copy(catalogPages = emptyList()) }
    }

    /** An answer belongs to the page that asked. What its songs are in the library comes with it. */
    private fun answerCatalogPage(page: CatalogPage, owned: Map<String, String> = emptyMap()) {
        _uiState.update { state ->
            state.copy(
                catalogPages = state.catalogPages.map { if (it.turn == page.turn) page else it },
                ownedRemoteTrackIds = state.ownedRemoteTrackIds + owned,
            )
        }
    }

    private fun changeArtistPage(turn: Long, change: (RemoteArtistDetailUi) -> RemoteArtistDetailUi) {
        _uiState.update { state ->
            state.copy(
                catalogPages = state.catalogPages.map { if (it is RemoteArtistDetailUi && it.turn == turn) change(it) else it },
            )
        }
    }

    fun sawArtistAlbums(turn: Long) = changeArtistPage(turn) { it.copy(hasSeenAlbums = true) }

    fun showLateAlbums(turn: Long) = changeArtistPage(turn) { it.withLate() }

    /** The page as it is known here, and once more when the rest of the albums was looked up. */
    private fun stagesOf(core: CoreClient, artist: FfiOnlineArtistMatch): Flow<FfiRemoteArtistDetail> = channelFlow {
        val more = object : CatalogArtistListener {
            override fun onPart(found: FfiRemoteArtistDetail) {
                trySend(found)
            }
        }
        send(core.getRemoteArtist(artist.id, artist.name, more))
    }.buffer(Channel.CONFLATED).flowOn(ioDispatcher)

    private fun loadCatalogPage(page: CatalogPage) {
        val (asked, missed) = when (page) {
            is RemoteAlbumDetailUi -> page.copy(isLoading = true) to
                { why: FfiCatalogEnd -> page.copy(isLoading = false, miss = why) }
            is RemoteArtistDetailUi -> page.copy(isLoading = true) to
                { why: FfiCatalogEnd -> page.copy(isLoading = false, miss = why) }
            // All that is known of it was in its row.
            is RemoteSongDetailUi -> return
        }
        answerCatalogPage(asked)
        catalogPageJobs.remove(page.turn)?.cancel()
        catalogPageJobs[page.turn] = viewModelScope.launch {
            try {
                val core = checkNotNull(coreClientProvider())
                when (asked) {
                    is RemoteAlbumDetailUi -> {
                        val found = withContext(ioDispatcher) { core.getRemoteAlbum(asked.album.id, asked.album.title) }
                        val local = _uiState.value.catalogStates.inLibrary(found.album)
                        val owned = withContext(ioDispatcher) { resolveOwnedRemoteAlbumTracks(core, found.tracks, local) }
                        // The search does not always say how many songs an album has.
                        val songs = found.album.trackCount ?: found.tracks.size.toUInt().takeIf { it > 0u }
                        val album = found.album.copy(trackCount = songs)
                        answerCatalogPage(asked.copy(album = album, tracks = found.tracks, isLoading = false, miss = null), owned)
                    }
                    is RemoteArtistDetailUi -> {
                        stagesOf(core, asked.artist).collect { found ->
                            val owned = withContext(ioDispatcher) { resolveOwnedRemoteTracks(core, found.topTracks, emptyList()) }
                            _uiState.update { it.copy(ownedRemoteTrackIds = it.ownedRemoteTrackIds + owned) }
                            changeArtistPage(asked.turn) { it.taking(found) }
                        }
                    }
                    is RemoteSongDetailUi -> Unit
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                answerCatalogPage(missed(catalogMiss(e, page.name)))
            }
        }
    }

    /** Shows an album of the catalog. Only the core knows the keys of one that was put together here. */
    fun openRemoteAlbum(album: FfiOnlineAlbumMatch) {
        val keyed = if (album.nameKey == null) coreClientProvider()?.keyed(album) ?: album else album
        openCatalogPage { turn -> RemoteAlbumDetailUi(keyed, turn = turn) }
    }

    fun searchArtistByName(artistName: String) {
        val trimmed = artistName.trim()
        if (trimmed.isEmpty()) return
        closeCatalogPages()
        _uiState.update {
            it.copy(
                selectedTab = AppTab.SEARCH,
                firstSongsStood = false,
                searchFilter = SearchFilter.ARTISTS,
            )
        }
        checkFolder()
        onSearchQueryChanged(trimmed)
        submitSearch()
    }

    /** The one button of an album in the catalog. */
    fun pressRemoteAlbum(album: FfiOnlineAlbumMatch) {
        val state = _uiState.value
        val states = state.catalogStates
        when {
            states.of(album) != CatalogSlot.Ready -> downloadRemoteAlbum(album)
            state.holdsAlbum(states.inLibrary(album)) -> togglePlayPause()
            else -> playRemoteAlbum(album)
        }
    }

    /** Plays an album of the catalog that is in the library, from its first song. */
    fun playRemoteAlbum(album: FfiOnlineAlbumMatch) {
        fun inLibrary() = _uiState.value.catalogStates.inLibrary(album)
        val asked = musicChoice()
        viewModelScope.launch {
            val local = inLibrary() ?: run {
                val core = coreClientProvider()
                withContext(ioDispatcher) {
                    runCatching { core?.let { SoulbeetWorkScheduler.syncLibrary(appContext, it) } }
                }
                refreshLibrarySnapshot()
                inLibrary()
            }
            when {
                local == null -> showNotice(localized(R.string.downloads_still_not_listed), isError = true)
                asked == musicChoice() -> playContainer("${AutoBrowseTree.PREFIX_ALBUM}${local.id}", local.name)
            }
        }
    }

    /** Whether Offline Only keeps the app from the catalog, which is told then. */
    private fun isHeldOffline(): Boolean {
        val isHeld = _uiState.value.config.offlineOnly
        if (isHeld) showNotice(localized(R.string.modal_offline_refused), isError = true)
        return isHeld
    }

    /** Why nothing can be downloaded with [cfg]. */
    private fun whyCatalogIsClosed(cfg: PersistedAppConfig): String? = when {
        cfg.offlineOnly -> localized(R.string.modal_offline_refused)
        !cfg.isConfigured -> localized(R.string.errors_server_unreachable)
        else -> null
    }

    /** Whether nothing can be downloaded with [cfg], which is told then. */
    private fun isCatalogClosed(cfg: PersistedAppConfig): Boolean =
        whyCatalogIsClosed(cfg)?.also { showNotice(it, isError = true) } != null

    /** While the list of transfers is old, what is asked for may be on its way already. */
    private fun whyListHolds(): String? =
        if (_uiState.value.holdsRequests) localized(R.string.search_held_no_connection) else null

    private fun isHeldByOldList(): Boolean = whyListHolds()?.also { showNotice(it, isError = true) } != null

    private fun setAlbumDownload(key: String, download: AlbumDownloadState) {
        _uiState.update { it.copy(albumDownloadStates = it.albumDownloadStates + (key to download)) }
    }

    private fun setTrackAcquire(key: String, acquire: TrackAcquireState) {
        _uiState.update { it.copy(trackAcquireStates = it.trackAcquireStates + (key to acquire)) }
    }

    fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch) = downloadRemoteAlbum(album, again = false)

    /** [again] asks also for one that waits for a source. */
    private fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch, again: Boolean) {
        val state = _uiState.value
        val cfg = state.config
        if (isCatalogClosed(cfg)) return
        val key = albumDownloadKey(album)
        when (state.catalogStates.of(album)) {
            is CatalogSlot.Getting, CatalogSlot.Ready -> return
            CatalogSlot.Choose -> if (!again) {
                openDownloadOptions(album)
                return
            }
            is CatalogSlot.InTransfers -> {
                setShowTransfersSheet(true)
                return
            }
            is CatalogSlot.Failed, CatalogSlot.Get -> Unit
        }
        if (isHeldByOldList()) return

        val asked = AlbumDownloadState.InFlight(albumTitle = album.title, artist = album.artist, albumId = album.id)
        val core = coreClientProvider()
        if (core == null) {
            val why = localized(R.string.search_held_connecting)
            setAlbumDownload(key, AlbumDownloadState.Failed(why, asked))
            showNotice(why, isError = true)
            return
        }
        if (state.transferSnapshot?.connected != true) {
            connectController.connectWsIfOnline(core, cfg, force = false)
        }
        setAlbumDownload(key, asked)

        val mySessionGen = sessionGen.get()
        val lists = state.transferSnapshot?.lists
        albumDownloadJobs[key]?.cancel()
        albumDownloadJobs[key] = viewModelScope.launch {
            try {
                val batchId = withContext(ioDispatcher) { core.downloadRemoteAlbum(album) }
                if (sessionGen.get() != mySessionGen) return@launch
                _uiState.update { now ->
                    // Offline Only or another account may have let go of it meanwhile.
                    val current = now.albumDownloadStates[key] as? AlbumDownloadState.InFlight ?: return@update now
                    // A list that came before the answer had no name to look for.
                    val isSettled = current.isSettled || now.transferSnapshot?.lists != lists
                    now.copy(
                        albumDownloadStates = now.albumDownloadStates +
                            (key to current.copy(batchId = batchId.ifBlank { current.batchId }, isSettled = isSettled)),
                    )
                }
                if (batchId.isNotBlank()) {
                    replayBufferedAutoDownloadEvents(batchId)
                }
                if (_uiState.value.albumDownloadStates[key] is AlbumDownloadState.InFlight) {
                    showNotice(localized(R.string.search_queued_item_download, album.title))
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                if (sessionGen.get() != mySessionGen || key !in _uiState.value.albumDownloadStates) return@launch
                val why = localized(
                    when (e) {
                        is FfiException.DownloadRefused -> albumFailure(e.code, e.problem)
                        is FfiException.Http, is FfiException.Offline -> R.string.errors_server_unreachable
                        else -> R.string.errors_try_again
                    },
                )
                setAlbumDownload(key, AlbumDownloadState.Failed(why, asked))
                showNotice(why, isError = true)
            } finally {
                albumDownloadJobs.remove(key)
            }
        }
    }

    fun openRemoteArtist(artist: FfiOnlineArtistMatch) = openCatalogPage { turn -> RemoteArtistDetailUi(artist, turn = turn) }

    /** Shows what is known of a song: its album, or the song alone when it has none. */
    fun openRemoteTrack(match: FfiOnlineTrackMatch) {
        val albumId = match.albumId?.trim()?.takeIf { it.isNotEmpty() }
        if (albumId == null) {
            openCatalogPage { turn -> RemoteSongDetailUi(match, turn) }
            return
        }
        openRemoteAlbum(
            FfiOnlineAlbumMatch(
                id = albumId,
                title = match.album,
                artist = match.artist,
                artistId = match.artistId,
                releaseDate = match.year?.toString(),
                coverUrl = match.coverUrl,
                mbid = match.releaseMbid,
                releaseTypes = emptyList(),
                trackCount = null,
                provider = match.provider,
                releaseGroupMbid = match.releaseGroupMbid,
            ),
        )
    }

    /** The artist of a song or an album. Without an id the name is searched for. */
    fun openRemoteArtistNamed(id: String?, name: String, provider: String) {
        val artistId = id?.trim().orEmpty()
        // The page of the artist may be the one this was opened from.
        val below = (_uiState.value.catalogPages.dropLast(1).lastOrNull() as? RemoteArtistDetailUi)?.artist
        when {
            below != null && (below.id == artistId || artistId.isEmpty() && below.name.equals(name.trim(), ignoreCase = true)) ->
                closeCatalogPage()
            artistId.isEmpty() -> searchArtistByName(name)
            else -> openRemoteArtist(
                FfiOnlineArtistMatch(
                    id = artistId,
                    name = name,
                    disambiguation = null,
                    pictureUrl = null,
                    fanCount = null,
                    mbid = null,
                    provider = provider,
                ),
            )
        }
    }

    /** The one button of a song in the catalog. A second try does what the first one would have done. */
    fun pressRemoteTrack(match: FfiOnlineTrackMatch) {
        val state = _uiState.value
        val states = state.catalogStates
        if (states.of(match) == CatalogSlot.Ready && state.holdsSong(states.songId(match))) {
            togglePlayPause()
            return
        }
        val failed = state.trackAcquireStates[acquireTrackKey(match)] as? TrackAcquireState.Failed
        getRemoteTrack(match, play = failed == null || failed.request.plays != null)
    }

    /** Lets the listener choose where [match] comes from. */
    fun openDownloadOptions(match: FfiOnlineTrackMatch) {
        val key = acquireTrackKey(match)
        val choice = _uiState.value.trackAcquireStates[key] as? TrackAcquireState.NeedsManualChoice
        val listed = _uiState.value.catalogStates.takeIf { it.of(match) == CatalogSlot.Choose }?.waiting(match)
        if (listed != null && choice?.candidates.isNullOrEmpty()) {
            pickSource(listed, key)
            return
        }
        if (choice != null) {
            openDownloadOptions(key, choice)
            return
        }
        openDownloadOptions(
            SourcePickFor(
                key = key,
                target = FfiPickTarget.Song(
                    title = match.title,
                    artist = match.artist,
                    album = match.album.trim().takeIf { it.isNotEmpty() },
                    recordingMbid = match.mbid.trim().takeIf { it.isNotEmpty() },
                    seconds = match.durationSecs.takeIf { it > 0u },
                    key = match.key,
                    disc = match.disc,
                    position = match.position,
                ),
            ),
        )
    }

    /** Gets a song of the catalog. Its row says by itself that it is here or on its way. */
    fun getRemoteTrack(match: FfiOnlineTrackMatch, play: Boolean) = getRemoteTrack(match, play, again = false)

    /** [again] asks also for one that waits for a source. */
    private fun getRemoteTrack(match: FfiOnlineTrackMatch, play: Boolean, again: Boolean) {
        val answer = askForTrack(match, play, again = again) as? TrackAnswer.Nothing ?: return
        if (!answer.isInRow) showNotice(answer.why, isError = true)
    }

    /** What came of asking for a song. */
    private sealed interface TrackAnswer {
        data object Asked : TrackAnswer

        /** It plays from the library, or its sources or Transfers opened. */
        data object Opened : TrackAnswer

        data class Nothing(val why: String, val isInRow: Boolean = false) : TrackAnswer
    }

    /**
     * The one way to ask the server for a song: once, however often it is pressed. It plays only with [play].
     * [ownedId] and [listed] tell of a song that has no row whether it is here or on its way.
     */
    private fun askForTrack(
        match: FfiOnlineTrackMatch,
        play: Boolean,
        ownedId: String? = null,
        listed: Map<String, FfiTransferState>? = null,
        again: Boolean = false,
    ): TrackAnswer {
        val state = _uiState.value.let { if (listed == null) it else it.copy(listedSongs = listed) }
        val cfg = state.config
        if (ownedId == null) whyCatalogIsClosed(cfg)?.let { return TrackAnswer.Nothing(it) }
        val key = acquireTrackKey(match)
        val slot = if (ownedId != null) CatalogSlot.Ready else state.catalogStates.of(match)
        when (slot) {
            is CatalogSlot.Getting -> return isOnItsWay
            CatalogSlot.Ready -> {
                val songId = ownedId ?: state.catalogStates.songId(match)
                if (!play || songId == null) {
                    return TrackAnswer.Nothing(localized(R.string.search_already_in_library, match.title), isInRow = true)
                }
                val asked = musicChoice()
                viewModelScope.launch { playAcquiredSongById(songId, match.title, asked) }
                return TrackAnswer.Opened
            }
            CatalogSlot.Choose -> if (!again) {
                openDownloadOptions(match)
                return TrackAnswer.Opened
            }
            is CatalogSlot.InTransfers -> {
                setShowTransfersSheet(true)
                return TrackAnswer.Opened
            }
            is CatalogSlot.Failed, CatalogSlot.Get -> Unit
        }
        if (listed?.get(key) in RUNNING_TRANSFERS) return isOnItsWay
        whyListHolds()?.let { return TrackAnswer.Nothing(it) }

        val core = coreClientProvider()
        if (core != null && state.transferSnapshot?.connected != true) {
            connectController.connectWsIfOnline(core, cfg, force = false)
        }

        val asked = TrackAcquireState.InFlight(
            artist = match.artist,
            title = match.title,
            album = match.album.trim().takeIf { it.isNotEmpty() },
            recordingMbid = match.mbid.trim().takeIf { it.isNotEmpty() },
            durationSecs = match.durationSecs.toLong().takeIf { it > 0L },
            catalogKey = match.key,
            disc = match.disc,
            position = match.position,
            shared = match.takeIf { listed != null && !play },
            plays = if (play) musicChoice() else null,
        )
        setTrackAcquire(key, asked)

        val mySessionGen = sessionGen.get()
        acquireRequestJobs[key]?.cancel()
        acquireRequestJobs[key] = viewModelScope.launch {
            fun failed(@StringRes text: Int) {
                // Offline Only or another account may have let go of it meanwhile.
                if (sessionGen.get() != mySessionGen || key !in _uiState.value.trackAcquireStates) return
                val why = localized(text)
                setTrackAcquire(key, TrackAcquireState.Failed(why, asked))
                showNotice(why, isError = true)
            }
            try {
                val outcome = apiClient.acquireAndPlay(
                    config = cfg,
                    artist = asked.artist,
                    title = asked.title,
                    album = asked.album,
                    recordingMbid = asked.recordingMbid,
                    durationSecs = asked.durationSecs,
                    catalogKey = asked.catalogKey,
                    disc = asked.disc,
                    position = asked.position,
                    playNow = play,
                )
                if (sessionGen.get() != mySessionGen) return@launch
                when (outcome) {
                    is AcquireAndPlayOutcome.AlreadyOwned ->
                        songArrived(key, asked, outcome.songId, isNew = false, mySessionGen = mySessionGen)

                    is AcquireAndPlayOutcome.Started -> {
                        val reqId = outcome.requestId.trim()
                        // A server that started again takes the row away, not the request.
                        val current = _uiState.value.trackAcquireStates[key]?.request ?: asked
                        val started = current.copy(
                            requestId = reqId.ifBlank { current.requestId },
                            batchId = outcome.batchId,
                            jobId = outcome.jobId,
                        )
                        // Its end can come before this answer.
                        if (reqId !in heardEnds) {
                            if (reqId.isNotEmpty()) {
                                acquireRequests[reqId] = key to started
                                outcome.jobId?.let { job ->
                                    runCatching { core?.followRequest(reqId, job, asked.artist, asked.title) }
                                }
                            }
                            setTrackAcquire(key, started)
                            // The next list comes only when something on it changes.
                            _uiState.value.transferSnapshot?.let { reconcileAcquisitionsFromTransferSnapshot(it) }
                        }
                        if (!play) showNotice(localized(R.string.search_queued_item_download, match.title))
                    }

                    is AcquireAndPlayOutcome.Failed -> {
                        val why = outcome.answer?.let { core?.refusal(it) }
                        failed(
                            when {
                                why != null -> downloadFailure(why.code, why.problem)
                                outcome.answer == null -> R.string.errors_server_unreachable
                                else -> R.string.errors_try_again
                            },
                        )
                    }
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failed(R.string.errors_try_again)
            } finally {
                acquireRequestJobs.remove(key)
            }
        }
        return TrackAnswer.Asked
    }

    private val isOnItsWay: TrackAnswer
        get() = TrackAnswer.Nothing(localized(R.string.search_state_already_downloading), isInRow = true)

    /**
     * The song [asked] for is in the library, where it may always have been. It plays unless other music
     * was chosen since, and what does not play is told.
     */
    private suspend fun songArrived(
        key: String,
        asked: TrackAcquireState.InFlight,
        songId: String,
        isNew: Boolean,
        mySessionGen: Long,
    ) {
        val core = coreClientProvider()
        val synced = withContext(ioDispatcher) {
            runCatching { core?.syncSongById(songId) }.getOrNull()
                ?: run {
                    pushWeatherCoordinatesToCore(core, _uiState.value.config)
                    runCatching { core?.let { SoulbeetWorkScheduler.syncLibrary(appContext, it) } }
                    runCatching { core?.getTrack(songId) }.getOrNull()
                }
        }
        if (sessionGen.get() != mySessionGen) return
        _uiState.update { state ->
            state.copy(
                trackAcquireStates = state.trackAcquireStates + (key to TrackAcquireState.InLibrary(songId)),
                ownedRemoteTrackIds = state.ownedRemoteTrackIds + (key to songId),
            )
        }
        val plays = playAcquiredSongById(songId, asked.title, asked.plays, synced)
        if (!plays) {
            showNotice(
                if (isNew) {
                    localized(R.string.search_added_named, asked.title)
                } else {
                    localized(R.string.search_already_in_library, asked.title)
                },
            )
        }
    }

    internal fun onAcquireAndPlayEvent(event: FfiAcquireAndPlayEvent) {
        val currentStates = _uiState.value.trackAcquireStates
        val reqId = event.requestId.trim()
        val known = acquireRequests[reqId]
        val key = known?.first ?: resolveAcquireEventKey(currentStates, event).key
        val waiting = currentStates[key] as? TrackAcquireState.InFlight
        val asked = when {
            waiting == null -> known?.second
            waiting.requestId == reqId || known == null && waiting.requestId.isNullOrBlank() -> waiting
            // The end of an earlier request says nothing about the one its row waits for now.
            else -> null
        }

        // Events initiated on another device must never hijack Android playback, pop up the
        // manual source picker, or show unrelated failure notices. On Ready, silently sync
        // the newly acquired track and refresh ownership.
        if (asked == null) {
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
        when (event.stage) {
            is FfiAcquireAndPlayStage.Ready,
            is FfiAcquireAndPlayStage.NeedsManualChoice,
            is FfiAcquireAndPlayStage.Failed,
            -> {
                acquireRequests.remove(reqId)
                heardEnds.addLast(reqId)
                if (heardEnds.size > HEARD_ENDS_KEPT) heardEnds.removeFirst()
            }
            else -> Unit
        }
        val request = asked.copy(
            requestId = reqId.ifBlank { asked.requestId },
            recordingMbid = event.recordingMbid?.trim()?.takeIf { it.isNotEmpty() } ?: asked.recordingMbid,
            isUnconfirmed = false,
        )

        when (val stage = event.stage) {
            is FfiAcquireAndPlayStage.Acquiring ->
                setTrackAcquire(key, request.copy(hasFiles = request.hasFiles || !stage.source.isNullOrBlank()))

            FfiAcquireAndPlayStage.Importing, FfiAcquireAndPlayStage.Indexing ->
                setTrackAcquire(key, request.copy(hasFiles = true))

            is FfiAcquireAndPlayStage.Ready -> {
                val mySessionGen = sessionGen.get()
                val songId = stage.navidromeSongId?.trim()?.takeIf { it.isNotEmpty() }
                viewModelScope.launch {
                    if (songId != null) {
                        songArrived(key, request, songId, isNew = !stage.alreadyOwned, mySessionGen = mySessionGen)
                        return@launch
                    }
                    val core = coreClientProvider()
                    withContext(ioDispatcher) {
                        pushWeatherCoordinatesToCore(core, _uiState.value.config)
                        runCatching { core?.let { SoulbeetWorkScheduler.syncLibrary(appContext, it) } }
                    }
                    if (sessionGen.get() != mySessionGen) return@launch
                    val found = core?.let {
                        withContext(ioDispatcher) { findLocalTrackByArtistTitle(it, request.artist, request.title) }
                    }
                    if (found != null) {
                        // The server names every song whose end is seen. This one was missed, and by
                        // now its listener may do something else.
                        val isMissed = stage.alreadyOwned
                        val own = if (isMissed) request.copy(plays = null) else request
                        songArrived(key, own, found.id, isNew = true, mySessionGen = mySessionGen)
                    } else {
                        _uiState.update { it.copy(trackAcquireStates = it.trackAcquireStates - key) }
                        refreshLibrarySnapshot()
                        showNotice(localized(R.string.search_added_named, request.title))
                    }
                }
            }

            is FfiAcquireAndPlayStage.NeedsManualChoice -> {
                val choiceState = TrackAcquireState.NeedsManualChoice(
                    searchId = stage.searchId,
                    candidates = stage.results,
                    bestScore = stage.bestScore,
                    threshold = stage.threshold,
                    request = request,
                )
                setTrackAcquire(key, choiceState)
                val shared = request.shared
                if (shared != null) {
                    tellOfChoice(request.title) { openDownloadOptions(shared) }
                } else if (stage.searchId.isNotEmpty()) {
                    // Without its search the news came late, and nobody waits for a sheet any more.
                    offerChoice(request.title) { openDownloadOptions(key, choiceState, byItself = it) }
                }
            }

            // It can still be on its way, so its row leads to Transfers and offers no second download.
            FfiAcquireAndPlayStage.Unconfirmed -> {
                val unconfirmed = request.copy(isUnconfirmed = true, plays = null)
                if (known != null) acquireRequests[reqId] = key to unconfirmed
                val look = localized(R.string.search_reason_on_its_way, request.title)
                val doubt = "${localized(R.string.search_state_not_confirmed)}. $look"
                setTrackAcquire(key, TrackAcquireState.NeedsAttention(unconfirmed, doubt))
                showNotice(doubt, isError = true)
            }

            is FfiAcquireAndPlayStage.Failed -> {
                if (stage.missesInLibrary) {
                    // Its file can have any name, so the request is what leads to it on the list.
                    setTrackAcquire(key, TrackAcquireState.NeedsAttention(request))
                    return
                }
                val why = localized(downloadFailure(stage.code, stage.problem))
                setTrackAcquire(key, TrackAcquireState.Failed(why, request))
                showNotice(why, isError = true)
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
        val entry = findAlbumDownloadByBatchId(_uiState.value.albumDownloadStates, batchId)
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
        val (key, download) = entry
        val request = download.request

        when (event) {
            // The server is still at it, whatever a new list of the transfers said.
            is FfiAutoDownloadEvent.Searching,
            is FfiAutoDownloadEvent.ScoringResults,
            -> setAlbumDownload(key, request.copy(isSettled = false))

            is FfiAutoDownloadEvent.PickedSource,
            is FfiAutoDownloadEvent.Downloading,
            -> setAlbumDownload(key, request.copy(hasFiles = true, isSettled = false))

            is FfiAutoDownloadEvent.FallbackToManual -> {
                val manual = AlbumDownloadState.NeedsManualChoice(
                    searchId = event.searchId,
                    candidates = event.results,
                    reason = event.reason,
                    request = request,
                )
                setAlbumDownload(key, manual)
                offerChoice(request.albumTitle) { openDownloadOptions(key, manual, byItself = it) }
            }

            is FfiAutoDownloadEvent.Failed -> {
                val why = localized(albumFailure(event.code, event.problem))
                setAlbumDownload(key, AlbumDownloadState.Failed(why, request))
                showNotice(why, isError = true)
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

    private suspend fun findOnTransfersList(songs: List<FfiOnlineTrackMatch>, albums: List<RemoteAlbumDetailUi>) {
        val listed = if (songs.isEmpty()) emptyMap() else askTransfersList(songs)
        val core = coreClientProvider()
        val missed = if (core == null) emptyList() else withContext(ioDispatcher) {
            albums.filter { page ->
                runCatching { core.missesSongsOf(page.album, page.tracks) }.getOrDefault(false)
            }
        }
        _uiState.update {
            it.copy(listedSongs = listed, missedAlbums = missed.mapTo(HashSet()) { page -> albumDownloadKey(page.album) })
        }
    }

    /** Why the files of a request did not come, or null while it is not over or was stopped. */
    private fun lostFiles(files: FfiStanding?): String? =
        (files as? FfiStanding.Failed)?.let { localized(problemText(it.problem)) }

    /** Whether the core still asks what became of the song, and tells its row. */
    private fun isAnswerOpen(asked: TrackAcquireState.InFlight): Boolean =
        asked.requestId?.let { acquireRequests[it]?.second?.jobId } != null

    /** Frees the row of a request in the end, should nobody tell what became of it. */
    private fun giveUpInTheEnd(requestId: String, key: String, isOutOfSight: Boolean) {
        if (!isOutOfSight) {
            givesUp.remove(requestId)?.cancel()
        } else if (givesUp[requestId]?.isActive != true) {
            givesUp[requestId] = viewModelScope.launch {
                delay(ORPHAN_INFLIGHT_MAX_TIMEOUT_MS)
                val row = _uiState.value.trackAcquireStates[key] as? TrackAcquireState.InFlight
                if (row?.requestId != requestId || acquireRequests.remove(requestId) == null) return@launch
                _uiState.update { it.copy(trackAcquireStates = it.trackAcquireStates - key) }
                scheduleCoreDomainSync(delayMs = 200L)
            }
        }
    }

    internal fun reconcileAcquisitionsFromTransferSnapshot(
        snapshot: FfiTransferSnapshot,
        nowMs: Long = System.currentTimeMillis(),
    ) {
        val waiting = snapshot.waiting
        val gone = lastWaiting.filter { last -> waiting.none { it.jobId == last.jobId || it.key == last.key } }
        lastWaiting = waiting
        _uiState.update { it.withoutChoices(gone) }
        val state = _uiState.value
        if (state.trackAcquireStates.isEmpty() && state.albumDownloadStates.isEmpty()) {
            settledLists = snapshot.lists
            return
        }

        fun isOrphaned(startedAtMs: Long, hasFiles: Boolean): Boolean {
            val elapsedMs = nowMs - startedAtMs
            return snapshot.freshness.allowsChanges &&
                (hasFiles && elapsedMs >= ORPHAN_ACTIVE_TRANSFER_TIMEOUT_MS || elapsedMs >= ORPHAN_INFLIGHT_MAX_TIMEOUT_MS)
        }

        var shouldSyncLibrary = false
        val nextTracks = state.trackAcquireStates.toMutableMap()
        for ((key, known) in state.trackAcquireStates) {
            val asked = when (known) {
                is TrackAcquireState.InFlight, is TrackAcquireState.NeedsAttention -> known.request ?: continue
                else -> continue
            }
            val files = snapshot.standing(asked.jobId, asked.batchId, asked.trackedTransferKeys)
            if (files == null && known is TrackAcquireState.NeedsAttention) continue
            val why = lostFiles(files)
            if (known is TrackAcquireState.InFlight && isAnswerOpen(asked)) {
                val isOutOfSight = snapshot.freshness.allowsChanges && files !is FfiStanding.Getting
                giveUpInTheEnd(asked.requestId.orEmpty(), key, isOutOfSight)
            }
            when {
                why != null -> nextTracks[key] = TrackAcquireState.Failed(why, asked)
                // Its listener stopped it, and no late word brings it back.
                files == FfiStanding.Free -> {
                    nextTracks.remove(key)
                    acquireRequests.values.removeIf { (row, _) -> row == key }
                }
                files == FfiStanding.NeedsMatch || files == FfiStanding.NotShown ->
                    nextTracks[key] = TrackAcquireState.NeedsAttention(asked)
                files == FfiStanding.Ready -> {
                    nextTracks[key] = asked
                    shouldSyncLibrary = true
                }
                files is FfiStanding.Getting -> nextTracks[key] = asked.copy(hasFiles = true)
                !isAnswerOpen(asked) && isOrphaned(asked.startedAtMs, asked.hasFiles || asked.trackedTransferKeys.isNotEmpty()) -> {
                    val ownedId = state.ownedRemoteTrackIds[key]
                    if (ownedId.isNullOrBlank()) {
                        nextTracks.remove(key)
                        shouldSyncLibrary = true
                    } else {
                        nextTracks[key] = TrackAcquireState.InLibrary(ownedId)
                    }
                }
            }
        }

        // What the server said while nobody listened is lost, and a new list says what became of it.
        val isNewList = snapshot.lists != settledLists
        settledLists = snapshot.lists
        val nextAlbums = state.albumDownloadStates.toMutableMap()
        for ((key, asked) in state.albumDownloadStates) {
            if (asked !is AlbumDownloadState.InFlight) continue
            val files = snapshot.standing(null, asked.batchId, asked.trackedTransferKeys)
            val why = lostFiles(files)
            when {
                why != null -> nextAlbums[key] = AlbumDownloadState.Failed(why, asked)
                files == FfiStanding.Free -> nextAlbums.remove(key)
                files is FfiStanding.Getting -> nextAlbums[key] = asked.copy(hasFiles = true)
                asked.isSettled -> Unit
                files == FfiStanding.Ready || files?.isLeft == true ||
                    isNewList && asked.batchId != null ||
                    isOrphaned(asked.startedAtMs, asked.hasFiles || asked.trackedTransferKeys.isNotEmpty()) -> {
                    nextAlbums[key] = asked.copy(isSettled = true)
                    shouldSyncLibrary = true
                }
            }
        }

        if (nextTracks != state.trackAcquireStates || nextAlbums != state.albumDownloadStates) {
            _uiState.update { it.copy(trackAcquireStates = nextTracks, albumDownloadStates = nextAlbums) }
        }
        if (shouldSyncLibrary) {
            scheduleCoreDomainSync(delayMs = 200L)
        }
    }

    /** Lets the listener choose where [album] comes from. */
    fun openDownloadOptions(album: FfiOnlineAlbumMatch) {
        val key = albumDownloadKey(album)
        val state = _uiState.value
        val listed = state.catalogStates.takeIf { it.of(album) == CatalogSlot.Choose }?.waiting(album)
        val choice = state.albumDownloadStates[key] as? AlbumDownloadState.NeedsManualChoice
        when {
            choice != null -> openDownloadOptions(key, choice)
            listed != null -> pickSource(listed, key)
            else -> openDownloadOptions(SourcePickFor(key, FfiPickTarget.Album(album.id, album.title, album.artist)))
        }
    }

    /** Tells that nobody is sure of a source for [title], and leads to the choice from every page. */
    private fun tellOfChoice(title: String, pick: () -> Unit) {
        val action = NoticeAction(localized(R.string.downloads_pick_source)) {
            dismissNotice()
            setShowTransfersSheet(false)
            pick()
        }
        postNotice(UiNotice(localized(R.string.search_toast_no_match, title), action = action), ACTION_NOTICE_DURATION_MS)
    }

    /** A page that opens by itself never takes the place of one in sight, so a notice leads to it then. */
    private fun offerChoice(title: String, open: (byItself: Boolean) -> Unit) {
        if (sourcePicks.shown.value == null) open(true) else tellOfChoice(title) { open(false) }
    }

    private fun openDownloadOptions(
        key: String,
        state: AlbumDownloadState.NeedsManualChoice,
        byItself: Boolean = false,
    ) = openDownloadOptions(
        SourcePickFor(
            key = key,
            target = state.request.run { FfiPickTarget.Album(albumId, albumTitle, artist) },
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
                title = state.request.title,
                artist = state.request.artist,
                album = state.request.album,
                recordingMbid = state.request.recordingMbid,
                seconds = state.request.durationSecs?.toUInt(),
                key = state.request.catalogKey,
                disc = state.request.disc,
                position = state.request.position,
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
            cfg.offlineOnly -> showNotice(localized(R.string.modal_offline_refused), isError = true)
            !cfg.isConfigured -> showNotice(localized(R.string.search_held_no_connection), isError = true)
            core == null -> showNotice(localized(R.string.search_held_connecting), isError = true)
            else -> {
                if (_uiState.value.transferSnapshot?.connected != true) {
                    connectController.connectWsIfOnline(core, cfg, force = false)
                }
                sourcePicks.open(core, of, byItself)
            }
        }
    }

    /** Whether it plays, which it does not once other music was chosen than when it was [asked] for. */
    private suspend fun playAcquiredSongById(
        songId: String,
        fallbackTitle: String,
        asked: Pair<Long, String?>?,
        prefetchedTrack: FfiTrack? = null,
    ): Boolean {
        val core = coreClientProvider()
        val track = prefetchedTrack ?: withContext(ioDispatcher) {
            runCatching { core?.getTrack(songId) }.getOrNull() ?: run {
                runCatching { core?.syncSongById(songId) }.getOrNull()
            } ?: run {
                pushWeatherCoordinatesToCore(core, _uiState.value.config)
                runCatching { core?.let { SoulbeetWorkScheduler.syncLibrary(appContext, it) } }
                runCatching { core?.getTrack(songId) }.getOrNull()
            }
        }
        refreshLibrarySnapshot()
        if (asked != musicChoice()) return false
        if (track != null) {
            playTrack(track, sourceLabel = "Library")
            if (!_uiState.value.isRemoteControlling) {
                showNotice(localized(R.string.search_playing_named, track.title))
            }
        } else {
            playContainer("${AutoBrowseTree.PREFIX_TRACK}$songId", fallbackTitle)
        }
        return true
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
            showNotice(needsServer(cfg), isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        val session = sessionGen.get()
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
                if (sessionGen.get() == session) _uiState.update { it.copy(playlistMutationInFlight = false) }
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
        val session = sessionGen.get()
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
                if (sessionGen.get() == session) _uiState.update { it.copy(playlistMutationInFlight = false) }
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
            showNotice(needsServer(cfg), isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        val session = sessionGen.get()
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
                if (sessionGen.get() == session) _uiState.update { it.copy(playlistMutationInFlight = false) }
            }
        }
    }

    fun deletePlaylist(playlistId: String, playlistName: String): Boolean {
        val cfg = _uiState.value.config
        if (cfg.offlineOnly || !cfg.isConfigured) {
            showNotice(needsServer(cfg), isError = true)
            return false
        }
        if (!tryAcquirePlaylistMutation()) return false
        val session = sessionGen.get()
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
                if (sessionGen.get() == session) _uiState.update { state ->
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
            showNotice(needsServer(cfg), isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        val session = sessionGen.get()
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
                if (sessionGen.get() == session) _uiState.update { it.copy(playlistMutationInFlight = false) }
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
            showNotice(needsServer(cfg), isError = true)
            return
        }
        if (!tryAcquirePlaylistMutation()) return
        val session = sessionGen.get()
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
                if (sessionGen.get() == session) _uiState.update { it.copy(playlistMutationInFlight = false) }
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

    fun onLyricsAction() {
        if (_uiState.value.needsSignIn) signInAgain() else fetchCurrentTrackLyrics()
    }

    fun signInAgain() {
        val state = _uiState.value
        if (state.needsSignIn && !state.staysOffline && state.config.isConfigured) {
            _uiState.update { it.copy(signingBackIn = true, failedSignIn = null) }
        }
    }

    fun cancelSignInAgain() {
        if (!_uiState.value.signingBackIn || isSigningIn()) return
        dismissQrScanner()
        _uiState.update { it.copy(signingBackIn = false, failedSignIn = null) }
        viewModelScope.launch { nativeOidcController.giveUp() }
    }

    fun fetchCurrentTrackLyrics() {
        if (_uiState.value.needsSignIn) return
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
        val generation = sessionGen.get()
        val fetchId = ++lyricsFetchSeq
        lyricsJob?.cancel()
        _uiState.update { it.copy(isFetchingLyrics = true, lyricsError = null) }
        lyricsJob = viewModelScope.launch {
            fun stillHere(): Boolean {
                val state = _uiState.value
                return fetchId == lyricsFetchSeq && generation == sessionGen.get() &&
                    state.effectivePlayback.currentTrackId == songId && !state.config.offlineOnly &&
                    state.config.isConfigured && state.config.account == cfg.account
            }
            try {
                val answer = apiClient.fetchLyrics(cfg, songId, pb.artist, pb.title)
                if (!stillHere()) return@launch
                val failure = answer.exceptionOrNull()
                _uiState.update {
                    val expired = sessions.needsSignIn(it.config)
                    it.copy(
                        lyricsData = answer.getOrNull(),
                        lyricsFetched = true,
                        needsSignIn = expired,
                        lyricsError = if (failure != null && !expired) localized(R.string.errors_try_again) else null,
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                if (stillHere()) _uiState.update {
                    it.copy(lyricsFetched = true, lyricsError = localized(R.string.errors_server_unreachable))
                }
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
        if (_uiState.value.connectState?.devices.orEmpty().none { it.deviceId == deviceId }) return
        if (_uiState.value.playback.isPlaying || _uiState.value.playback.playWhenReady) {
            mediaBridge.pause()
        }
        setControlledDeviceInternal(deviceId, clearDismissed = true)
    }

    /**
     * Returns UI controls to local Android playback without interrupting any remote device.
     */
    fun switchToLocalControl() {
        leaveControl()
    }

    /** The device that is left is remembered, so that it does not take this phone back by itself. */
    private fun leaveControl() {
        rememberLeft()
        setControlledDeviceInternal(null, clearDismissed = false)
    }

    private fun rememberLeft() =
        _uiState.value.run { leftDevices.leave(connectState, config.deviceId, _controlledDeviceId.value) }

    /**
     * Without a connection of its own this phone reaches nobody, so music that is started plays here
     * and control ends. False while the controlled device or another one can be reached.
     */
    private fun playsHereInstead(): Boolean {
        if (_uiState.value.reach != Reach.NOBODY) return false
        switchToLocalControl()
        return true
    }

    internal fun playOnTv(handoff: TvHandoff) {
        val tv = connectController.tvConnect ?: return
        viewModelScope.launch {
            tv.claim(handoff, coreClientProvider()) { _uiState.value }
        }
    }

    /** The move that is still open, for the screens. */
    val deviceMove: StateFlow<DeviceMove?> = connectController.moves.open

    /** The device with music of its own that the listener has tapped. */
    val moveQuestion: StateFlow<MoveQuestion?> = connectController.moves.question

    fun closeMoveQuestion() = connectController.moves.askWhich(null)

    /** Moves what the phone shows to [targetDeviceId], its own music or that of the controlled device. */
    fun transferPlaybackToDevice(targetDeviceId: String, replaces: String? = null) {
        // The listener decides about the music there now, so the list alone ends no control.
        automaticRemote = false
        musicMover.moveTo(targetDeviceId, replaces)
    }

    fun moveMusicAgain() = musicMover.moveAgain()

    fun keepMusicHere() = musicMover.stay()

    private data class RemoteVolume(val level: Float, val muted: Boolean)

    /** The device and its buttons for everything outside the screens. */
    private fun playerOf(device: Elsewhere, playback: MediaPlaybackUiState, volume: RemoteVolume) = ControlledPlayer(
        deviceId = device.id,
        playback = playback.copy(sourceLabel = device.name),
        playPause = { on -> sendRemoteCommand(ElsewhereAct.Play(on).command()) },
        next = { skipNext() },
        decide = { song, decision -> decisions.decide(song, decision) },
        platform = device.platform,
        away = device.away,
        live = ControlledPlayer.Live(volume.level, { playbackPositionMs.value }, volume.muted) { act ->
            when (act) {
                is ElsewhereAct.Play -> sendRemoteCommand(act.command())
                ElsewhereAct.Previous -> skipPrevious()
                is ElsewhereAct.SeekTo -> seekTo(act.positionMs)
                is ElsewhereAct.Volume -> setRemoteVolume(act.volume)
                is ElsewhereAct.Mute -> setRemoteMute(act.muted)
            }
        },
    )

    private inner class PhoneMoving : MovingPhone {
        override val deviceId get() = _uiState.value.config.deviceId
        override val controlledId get() = _controlledDeviceId.value
        override val controlledName get() = _uiState.value.elsewhere?.name
        override val connectState get() = _uiState.value.connectState
        override val isOffline get() = _uiState.value.config.offlineOnly
        override val isPlayingHere get() = mediaRepository.playbackState.value.playsSong

        override fun nameOf(device: FfiConnectDevice) =
            _uiState.value.deviceNames().of(device.deviceId, device.name)

        override fun musicNow(): FfiPlaybackSnapshot {
            if (controlledId == null) return ownMusic()
            return musicOfControlledDevice(
                snapshot = _uiState.value.controlledSnapshot,
                receivedAtWallMs = remoteSnapshotReceivedWallMs,
                optimisticRemoteSeek = optimisticRemoteSeek,
            )
        }

        override fun ownMusic() = connectController.buildLocalPlaybackSnapshot()

        override suspend fun pauseHere(): Boolean {
            connectController.supersedeQueueCommand()
            mediaBridge.pause()
            return withTimeoutOrNull(1_000L) {
                mediaRepository.playbackState.first { !it.tvPlaybackActive && !it.playsSong }
            } != null
        }

        override suspend fun handOver(send: suspend (FfiPlaybackSnapshot) -> Unit) {
            val music = connectController.buildLocalPlaybackSnapshot()
            val playId = music.activePlay?.playId ?: return send(music)
            try {
                val counted = mediaRepository.freezeTransfer(playId, true)
                send(if (counted == null) music else music.copy(activePlay = counted))
            } finally {
                mediaRepository.freezeTransfer(playId, false)
            }
        }

        override fun musicChosen() = this@MainViewModel.musicChosen()

        override fun playHere() = mediaBridge.play()

        override fun playThere(device: MoveEnd) {
            val sent = remoteCommands.send(device.deviceId, listOf(FfiConnectCommand.Play))
            viewModelScope.launch { if (!sent.await()) showNotReached(device.name) }
        }

        override fun control(deviceId: String) = setControlledDeviceInternal(deviceId, clearDismissed = true)

        override fun letGo() = switchToLocalControl()

        override fun keepOut() = rememberLeft()

        override fun takeMusic(fromDeviceId: String, music: FfiPlaybackSnapshot) {
            val away = _uiState.value.awayDevice?.takeIf { it.deviceId == fromDeviceId }
            val dropped = droppedSongs.value + mediaRepository.pendingDropTrackIds.value
            val placeMs = _effectivePlaybackPositionMs.value
            val comes = if (away == null) music else away.lastSeenMusic(placeMs, System.currentTimeMillis()) { it in dropped }
            leaveControl()
            if (comes == null) return showNotice(savedLanguageString(R.string.player_connect_back_here))
            connectController.takeOver(fromDeviceId, comes.copy(receipt = null), wasAway = away != null)
        }

        override fun saysNotReached(deviceName: String) = showNotReached(deviceName)
    }

    /**
     * Persists the updated device name in [AppPreferencesStore] and broadcasts it over Soulbeet
     * Connect so sibling devices update immediately.
     */
    fun renameConnectDevice(newName: String) {
        val trimmed = newName.trim()
        if (trimmed.isEmpty()) {
            showNotice(savedLanguageString(R.string.player_devices_name_empty), isError = true)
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
                    connectController.refreshConnectState(core)
                }
            }
            showNotice(savedLanguageString(R.string.player_devices_renamed, savedName))
        }
    }

    /** Nothing may change on the screen when this says so. */
    private fun saysDeviceIsAway(): Boolean {
        val away = _uiState.value.elsewhere?.takeIf { it.away } ?: return false
        showNotReached(away.name)
        return true
    }

    private fun showNotReached(deviceName: String) =
        showNotice(savedLanguageString(R.string.player_connect_not_reached, deviceName), isError = true)

    private fun nameOfDevice(deviceId: String): String = _uiState.value.run {
        deviceNames().of(deviceId, controlledDevice?.name.orEmpty())
    }

    private fun sendRemoteCommand(
        command: FfiConnectCommand,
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
        val deviceName = nameOfDevice(targetId)
        val sent = remoteCommands.send(targetId, listOf(command))
        viewModelScope.launch {
            if (!sent.await()) return@launch showNotReached(deviceName)
            when (command) {
                is FfiConnectCommand.EnqueueNext -> confirmQueueAction(command.songIds.size, playNext = true)
                is FfiConnectCommand.EnqueueLast -> confirmQueueAction(command.songIds.size, playNext = false)
                else -> Unit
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
        if (targetOverride == null && playsHereInstead()) return false
        if (targetOverride == null && saysDeviceIsAway()) return true
        // An album or a playlist was chosen when it was pressed, before its songs were looked up.
        if (targetOverride == null) musicChosen()
        val safeIdx = startIndex.coerceIn(0, songIds.lastIndex)
        val deviceName = nameOfDevice(targetId)
        val loadCommand = FfiConnectCommand.LoadQueue(
            songIds = songIds,
            startIndex = safeIdx.toUInt(),
            startPositionMs = startPositionMs.coerceAtLeast(0).toULong(),
            autoplay = true,
        )
        val sent = remoteCommands.send(targetId, listOfNotNull(shuffle?.let(FfiConnectCommand::SetShuffle), loadCommand))
        viewModelScope.launch {
            if (!sent.await()) showNotReached(deviceName)
        }
        return true
    }

    /** Known once the devices are: a device that has left or holds nothing is not controlled again. */
    private fun takesUp(state: FfiConnectState?): String? {
        val id = followedBefore.value ?: return null
        if (state?.connected != true || state.devices.isEmpty()) return null
        followedBefore.value = null
        return id.takeIf { state.shows(it) && state.snapshotOf(it)?.hasTransferableContent() == true }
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
        leftDevices.hear(state)

        val prevControlled = _controlledDeviceId.value
        val goesOnWith = takesUp(state)
        val prevEffectiveTrackId = _uiState.value.effectivePlayback.currentTrackId
        val nextControlled = if (config.offlineOnly || connectController.tvConnect != null) {
            null
        } else {
            resolveRemoteControlTarget(
                connectState = state,
                selfDeviceId = selfId,
                currentControlledId = prevControlled ?: goesOnWith,
                localPlayback = SoulbeetMediaRepository.shared.playbackState.value.takeIf {
                    phoneQueueChecked && !it.offlineOnly && !musicMover.hasPendingMove
                }?.let { if (clips.holdsMusic) it.copy(isPlaying = true) else it },
                dismissedDeviceId = state?.activeDeviceId?.takeIf { it in leftDevices },
                automaticRemote = automaticRemote,
                followPlayingDevice = config.followPlayingDevice,
            )
        }

        val prevControlledSnap = _uiState.value.controlledSnapshot
        val isAway = deviceReach.isAway(state, nextControlled)
        if (!isAway) lastSeenDevice = nextControlled?.let { state?.deviceNow(it) }
        val away = lastSeenDevice?.takeIf { isAway && it.deviceId == nextControlled }
        val nextSnap = if (away != null) {
            away.snapshot
        } else {
            nextControlled?.let { state?.snapshotOf(it) }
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
            automaticRemote = nextControlled != null && nextControlled != goesOnWith
            _controlledDeviceId.value = nextControlled
            decisions.playerChanged()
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
                knownDevices = connectController.known.meet(state, selfId),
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
    }

    private fun controlledDeviceIsLost() {
        val lost = _uiState.value.elsewhere?.takeIf { it.away } ?: return
        val question = moveQuestion.value?.takeIf { it.device.deviceId != _uiState.value.config.deviceId }
        leaveControl()
        connectController.moves.askWhich(question)
        showNotice(savedLanguageString(R.string.player_connect_lost, lost.name))
    }

    private fun setControlledDeviceInternal(deviceId: String?, clearDismissed: Boolean) {
        automaticRemote = false
        followedBefore.value = null
        connectController.moves.forget()
        deviceReach.forget()
        if (clearDismissed) leftDevices.clear()
        val prevControlled = _controlledDeviceId.value
        val prevEffectiveTrackId = _uiState.value.effectivePlayback.currentTrackId
        _controlledDeviceId.value = deviceId
        lastSeenDevice = deviceId?.let { _uiState.value.connectState?.deviceNow(it) }
        SoulbeetMediaRepository.shared.setRemoteControlling(deviceId != null)
        optimisticRemoteSeek = null
        lastRemoteSnapshotKey = null
        remoteSnapshotReceivedWallMs = if (deviceId != null) System.currentTimeMillis() else null

        val switchedDevice = deviceId != prevControlled
        if (switchedDevice) {
            decisions.playerChanged()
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
        refreshAccountSettings()
        val prevEpoch = lastServerEpoch
        val prevRevs = appliedRevisions
        if (prevEpoch == null || prevRevs == null) {
            // Initial connect: record baseline and trigger a light delta sync to catch mutations
            // made on other devices while this app was closed.
            lastServerEpoch = serverEpoch
            appliedRevisions = revisions
            scheduleCoreDomainSync(delayMs = 300L)
            shareInbox.reload()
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
            shareInbox.reload()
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
        if (mixesAdvanced || settingsAdvanced) {
            scheduleMixesDomainRefresh(alsoSyncCore = !needsCoreSync)
        }
        if (notificationsAdvanced) {
            shareInbox.reload()
        }
    }

    private fun clearOrphanedInFlightStatesAfterRestart() {
        // The core still asks what became of a job.
        acquireRequests.values.removeIf { (_, asked) -> asked.jobId == null }
        pendingAutoDownloadEvents.clear()
        _uiState.update { state ->
            val snap = state.transferSnapshot
            val nextTracks = state.trackAcquireStates.filterValues { st ->
                st !is TrackAcquireState.InFlight || isAnswerOpen(st) ||
                    snap?.standing(st.jobId, st.batchId, st.trackedTransferKeys) is FfiStanding.Getting
            }
            val nextAlbums = state.albumDownloadStates.filterValues { st ->
                st !is AlbumDownloadState.InFlight ||
                    snap?.standing(null, st.batchId, st.trackedTransferKeys) is FfiStanding.Getting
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
        if (domain == "settings") refreshAccountSettings()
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
                if (currentRev != null && rev == currentRev + 1uL) {
                    if (resourceId == "lrclib_word_timing") return
                    if (resourceId == "scrobble_discovery_previews") {
                        if (!_uiState.value.showSettingsSheet) refreshDiscoveryHistory()
                        return
                    }
                }
                coreClientProvider()?.let { refreshEndlessSettingsFromCore(it) }
                scheduleCoreDomainSync()
                refreshRemoteDiscoveryData(cfg)
            }
            "mixes", "discovery" -> scheduleMixesDomainRefresh(alsoSyncCore = true)
            "notifications" -> shareInbox.reload()
        }
    }

    internal fun applyRemoteCurationPatch(patch: FfiCurationPatch, alreadyRemoved: Boolean = false) {
        val songId = patch.songId.trim()
        if (songId.isEmpty()) return
        patch.starred?.let { showRemoteHeart(songId, it) }
        val patchRating = patch.rating?.toInt()?.coerceIn(0, 5)?.takeIf { oneStarRatings.reported(songId, it) }
        val removedFromDiscovery = patch.kept == true || patch.dropped == true
        if (removedFromDiscovery) {
            hiddenTriageIds.update { it + songId }
        }
        if (patch.dropped == true) {
            droppedSongs.update { it + songId }
            // Audio-safe cross-device drop cleanup: remove all occurrences that are not heard now
            // from the local queue (keeping active playback uninterrupted) and purge local SQLite
            // track + sonic rows so offline Endless never recommends a remotely dropped track.
            mediaRepository.songIsGone(songId)
            removeUpcomingTrackFromQueueAction(songId)
            oneStarRatings.forget(songId)
            if (!alreadyRemoved) viewModelScope.launch(ioDispatcher) {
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
        _uiState.update { it.copy(librarySyncFailed = false) }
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
            } else if (sessionGen.get() == mySessionGen) {
                _uiState.update { it.copy(librarySyncFailed = true) }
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
                        imported.size > 1 -> LocalizedContext.wrapSaved(appContext).resources
                            .getQuantityString(R.plurals.android_plural_added_to_library, imported.size, imported.size)
                        imported[0].isNotBlank() -> savedLanguageString(R.string.search_added_named, imported[0].trim())
                        else -> savedLanguageString(R.string.android_added_to_library)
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

    private fun connectWsIfOnline(
        core: CoreClient,
        cfg: PersistedAppConfig = _uiState.value.config,
        force: Boolean = false,
    ) {
        connectController.connectWsIfOnline(core, cfg, force = force)
    }

    internal suspend fun refreshLibrarySnapshot(refreshTracks: Boolean = true, afterSync: Boolean = false) {
        val core = coreClientProvider() ?: return
        val read = libraryRead.updateAndGet { LibraryRead(afterSync || it.afterSync) }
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
            val pending = runCatching { core.listDiscoveryTriage(pendingOnly = true) }.getOrNull()
            val discovery = pending ?: _uiState.value.discoveryTracks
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
            val libraryStats = runCatching { core.libraryStats() }.getOrNull()

            val triageSongIds = discovery
                .filterNot { it.isSeasonal }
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
            // The mix may arrive before the song is indexed, including while a Keep is
            // being imported. A local metadata refresh must not undo that decision.
            val keptInMix = trackSnap.keptSongs - droppedSongs.value
            suspend fun refreshMixSongs(tracks: List<FfiTrack>): List<FfiTrack>? {
                if (tracks.isEmpty()) return null
                val fresh = runCatching { core.getTracksByIds(tracks.map { it.id }) }
                    .getOrNull()?.associateBy { it.id } ?: return null
                return tracks.mapNotNull { old ->
                    fresh[old.id] ?: old.takeIf { it.id in keptInMix }
                }.withKept(keptInMix)
            }
            val openMixDetail = trackSnap.selectedMixDetail
            val refreshedMixDetailTracks = openMixDetail?.takeUnless { it.isLoading }?.let { detail ->
                val playlist = detail.mix.navidromePlaylistId?.takeIf { it.isNotBlank() }?.let { id ->
                    runCatching { core.listTracksByPlaylist(id) }.getOrNull()?.takeIf { it.isNotEmpty() }
                }
                if (playlist == null) {
                    refreshMixSongs(detail.tracks)
                } else {
                    // A kept preview still carries the mix's seasonal flag until the playlist
                    // supplies the library copy. Later playlist changes then apply normally.
                    detail.tracks.filter { it.isSeasonal && it.id in keptInMix }.fold(playlist) { songs, kept ->
                        songs.restoreItem(detail.tracks, kept.id) { it.id }
                    }.withKept(keptInMix)
                }
            }
            val openInlinePreview = trackSnap.inlineMixPreview
            val refreshedInlinePreviewTracks = openInlinePreview?.takeUnless { it.isLoading }?.let {
                refreshMixSongs(it.tracks)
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
            val fresh = trackSnap.copy(albums = albums).catalogStates
            for (page in trackSnap.catalogPages) {
                freshlyOwnedRemote += when (page) {
                    is RemoteAlbumDetailUi -> resolveOwnedRemoteAlbumTracks(core, page.tracks, fresh.inLibrary(page.album))
                    is RemoteArtistDetailUi -> resolveOwnedRemoteTracks(core, page.detail?.topTracks.orEmpty(), emptyList())
                    is RemoteSongDetailUi -> resolveOwnedRemoteTracks(core, listOf(page.song), emptyList())
                }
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

            // 4. Reload active local playback track details, discovery info, and queue tracks.
            val activeLocalTrackId = trackSnap.playback.currentTrackId?.takeIf { it.isNotBlank() }
            val localRead = activeLocalTrackId?.let { id -> runCatching { core.getTrack(id) } }
            val freshCurrentTrack = localRead?.getOrNull()
            val freshCurrentDiscovery = activeLocalTrackId?.let { id -> discovery.firstOrNull { it.songId == id } }
            // Both decisions clear the pick. A Keep can arrive before the first local track does.
            val wasSeasonal = shownBefore?.isSeasonal == true && shownBefore.trackId == activeLocalTrackId
            val indexed = trackSnap.currentTrackDetails?.takeIf { it.id == activeLocalTrackId }
            val knownPick = wasSeasonal &&
                (trackSnap.currentDiscoveryInfo?.songId == activeLocalTrackId || indexed?.leavesWithSeason == true)
            val missing = knownPick && freshCurrentDiscovery == null && freshCurrentTrack == null
            val removed = read.afterSync && missing && indexed != null && pending != null && localRead?.isSuccess == true
            val staysSeasonal = when {
                freshCurrentDiscovery != null -> freshCurrentDiscovery.isSeasonal
                freshCurrentTrack?.isDiscovery == true -> freshCurrentTrack.isSeasonal
                !wasSeasonal || freshCurrentTrack == null || freshCurrentTrack.starred -> false
                pending == null -> true
                knownPick -> false
                // A mix can arrive before its first local row. Unknown still means a preview.
                read.afterSync -> runCatching { core.classifyDiscovery(freshCurrentTrack.id) }.getOrNull() != false
                else -> true
            }
            val remoteId = trackSnap.controlledSnapshot?.songId?.takeIf { read.afterSync && pending != null }
            val remoteRead = remoteId?.let { id -> runCatching { core.getTrack(id) } }
            val remotePick = remoteId?.let { id -> discovery.firstOrNull { it.songId == id } }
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

            if (libraryRead.get() !== read) return@withContext

            _uiState.update { state ->
                if (libraryRead.get() !== read) return@update state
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
                    state.selectedMixDetail != null && state.selectedMixDetail === openMixDetail
                ) {
                    state.selectedMixDetail.copy(tracks = refreshedMixDetailTracks)
                } else {
                    state.selectedMixDetail
                }
                val nextInlinePreview = if (refreshedInlinePreviewTracks != null &&
                    state.inlineMixPreview != null && state.inlineMixPreview === openInlinePreview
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
                val sameActiveTrack = activeLocalTrackId != null &&
                    state.playback.currentTrackId == activeLocalTrackId
                val refreshed = if (remoteId != null && state.controlledSnapshot?.songId == remoteId &&
                    state.controlledDeviceId == trackSnap.controlledDeviceId && remoteId !in state.keptSongs &&
                    (remotePick != null || remoteRead?.isSuccess == true)
                ) {
                    state.afterRemoteSync(remoteId, remoteRead?.getOrNull(), remotePick)
                } else state
                val shown = libraryTracks.apply(refreshed, rereadTracks).copy(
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
                    currentTrackDetails = if (sameActiveTrack && freshCurrentTrack != null) {
                        freshCurrentTrack
                    } else {
                        state.currentTrackDetails
                    },
                    currentDiscoveryInfo = if (sameActiveTrack && (!missing || removed)) {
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
                    libraryStats = libraryStats,
                    recentTracks = recent,
                )
                heartPresses.over(shown)
            }
            if (_uiState.value.libraryCategory == LibraryCategory.STATS) loadLibraryInsights()

            // Push fresh active track context to SoulbeetMediaRepository so MiniPlayer and
            // NowPlayingSheet reflect cross-device star/rating/keep/cache changes immediately.
            val latestState = _uiState.value
            // A decision made here or on the lock screen while this was read is newer.
            val stillCurrent = latestState.playback.currentTrackId == activeLocalTrackId &&
                mediaRepository.playbackState.value.toTrackActionContext() == shownBefore &&
                libraryRead.get() === read
            if (stillCurrent && removed) {
                withContext(Dispatchers.Main.immediate) {
                    if (libraryRead.get() === read &&
                        mediaRepository.playbackState.value.toTrackActionContext() == shownBefore
                    ) {
                        applyRemoteCurationPatch(
                            FfiCurationPatch(activeLocalTrackId, null, null, dropped = true, kept = null),
                            alreadyRemoved = true,
                        )
                    }
                }
            } else if (stillCurrent && freshCurrentTrack != null && (!latestState.isRemoteControlling || wasSeasonal)) {
                latestState.playback.toTrackActionContext()?.let { ctx ->
                    mediaRepository.updateTrackContext(
                        ctx.copy(
                            // With what was pressed since the read began.
                            isStarred = (latestState.currentTrackDetails ?: freshCurrentTrack).starred,
                            userRating = freshCurrentTrack.userRating.toInt(),
                            isPendingDiscovery = freshCurrentDiscovery?.isSeasonal == false,
                            isSeasonal = staysSeasonal,
                            discoveryTrackId = freshCurrentDiscovery?.id,
                        ),
                    )
                }
            }
            if (read.afterSync && pending != null && localRead?.isFailure != true && remoteRead?.isFailure != true) {
                libraryRead.compareAndSet(read, LibraryRead())
            }
        }
    }

    private suspend fun refreshOutboxAndCacheStats() {
        val core = coreClientProvider() ?: return
        withContext(ioDispatcher) {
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
                    droppedHere = null,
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
            val willFetchLyrics = !state.needsSignIn && trackChanged && state.showLyricsPanel && SoulbeetApplication.isAppInForeground.value
            shouldFetchLyrics = willFetchLyrics
            val canFetchLyricsOnline = state.config.isConfigured && !state.config.offlineOnly
            // A song that moved, left or came back is known. Show the new order at once.
            val known = queueIds.mapNotNull(queueTracksById::get).takeIf { it.size == queueIds.size }
            val loadingQueue = known == null && queueIds.isNotEmpty() && (queueChanged || state.queueTracks.isEmpty())
            state.copy(
                playback = pb,
                droppedHere = state.droppedHere?.takeIf { it == trackId },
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

    private fun localized(@StringRes text: Int, vararg values: Any): String =
        LocalizedContext.wrapSaved(appContext).getString(text, *values)

    private fun showNotice(message: String, isError: Boolean = false) {
        // As long as it takes to read, like on the other clients.
        val error = (message.length * NOTICE_MS_PER_LETTER).coerceIn(ERROR_NOTICE_DURATION_MS, LONGEST_NOTICE_MS)
        postNotice(UiNotice(message, isError = isError), if (isError) error else INFO_NOTICE_DURATION_MS)
    }

    private fun postNotice(next: UiNotice, durationMs: Long) {
        // It would be about the account that is leaving.
        if (signOut.isRunning) return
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

    // Keep this after every instance property. Playback, Connect and library observers
    // can all run synchronously as soon as they subscribe.
    init {
        startObservers()
        lasting = viewModelScope.coroutineContext.job.children.toSet()
        boot()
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
        private const val SERVER_ANSWER_MS = 10_000L
        private const val CONFIRMATION_DURATION_MS = 1_800L
        private const val INFO_NOTICE_DURATION_MS = 3_000L
        private const val ERROR_NOTICE_DURATION_MS = 4_500L
        private const val LONGEST_NOTICE_MS = 8_000L
        private const val NOTICE_MS_PER_LETTER = 55L
        private const val ACTION_NOTICE_DURATION_MS = 8_000L
        private const val LOCAL_SEARCH_DEBOUNCE_MS = 60L
        private const val REMOTE_SEARCH_DEBOUNCE_MS = 250L
        private const val LIBRARY_ANSWER_MS = 1_500L
        private const val COARSE_LOCATION_DELTA_THRESHOLD = 0.05
        private const val DISCOVERY_PROGRESS_POLL_INTERVAL_MS = 4_000L
        private const val MAX_DISCOVERY_PROGRESS_POLL_ERRORS = 3
        private const val AUTO_DOWNLOAD_BUFFER_TTL_MS = 30_000L
        private const val MAX_BUFFERED_AUTO_DOWNLOAD_EVENTS = 16
        private const val HEARD_ENDS_KEPT = 32
        private const val ORPHAN_ACTIVE_TRANSFER_TIMEOUT_MS = 20_000L
        private const val ORPHAN_INFLIGHT_MAX_TIMEOUT_MS = 15L * 60L * 1_000L
        private const val SHARED_BATCH_POLL_INTERVAL_MS = 3_000L
        private const val SHARED_BATCH_POLL_MAX_ATTEMPTS = 10
    }
}

internal fun buildDiscoveryTriageDeck(
    discovery: List<FfiDiscoveryTrack>,
    hidden: Set<String>,
    triageTrackMap: Map<String, FfiTrack>,
    offlineIds: Set<String>,
): List<TriageCardItem> {
    return discovery
        .filterNot { d ->
            d.isSeasonal ||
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

private val RUNNING_TRANSFERS = setOf(
    FfiTransferState.QUEUED,
    FfiTransferState.DOWNLOADING,
    FfiTransferState.WAITING,
    FfiTransferState.ORGANIZING,
    FfiTransferState.ADDING,
)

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

private fun FfiSearchResults.withoutCatalog() = copy(
    onlineTracks = emptyList(),
    onlineAlbums = emptyList(),
    onlineArtists = emptyList(),
    remoteProvider = null,
    remoteFallbackUsed = false,
)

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


internal fun formatReleaseYear(releaseDate: String?): String? {
    val trimmed = releaseDate?.trim().orEmpty()
    if (trimmed.length < 4) return null
    val prefix = trimmed.substring(0, 4)
    return if (prefix.all { it.isDigit() }) prefix else null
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

private fun MediaPlaybackUiState.blocksAutomaticControl(followPlayingDevice: Boolean): Boolean =
    isPlaying || playWhenReady || isBuffering ||
        (!followPlayingDevice && (!currentTrackId.isNullOrBlank() || queueTrackIds.isNotEmpty()))

// A null playback state holds off automatic control during restore and moves.
internal fun resolveRemoteControlTarget(
    connectState: FfiConnectState?,
    selfDeviceId: String,
    currentControlledId: String?,
    localPlayback: MediaPlaybackUiState?,
    dismissedDeviceId: String?,
    automaticRemote: Boolean = false,
    followPlayingDevice: Boolean = false,
): String? {
    val blocked = localPlayback == null || localPlayback.blocksAutomaticControl(followPlayingDevice)
    if (currentControlledId != null) {
        if (currentControlledId == selfDeviceId) return null
        if (automaticRemote && blocked) return null
        // A short break ends nothing: the device comes back, or [MainViewModel] gives up on it.
        if (!connectState.shows(currentControlledId)) return currentControlledId
        if (!automaticRemote || connectState?.activeDeviceId == currentControlledId) return currentControlledId
        // The music moves on. What is shown stays until the next device has answered.
        val next = connectState?.activeDeviceId?.takeIf { it != selfDeviceId }?.let(connectState::snapshotOf)
        if (next?.receipt?.settled == false) return currentControlledId
    }

    if (connectState == null || !connectState.connected) return null
    if (blocked || selfDeviceId.isBlank()) return null
    val activeId = connectState.activeDeviceId ?: return null
    if (activeId.isBlank() || activeId == selfDeviceId || activeId == dismissedDeviceId) return null
    val activeSnap = connectState.takeIf { it.shows(activeId) }?.snapshotOf(activeId)
    return activeId.takeIf { activeSnap?.isPlaying == true && activeSnap.hasTransferableContent() }
}

internal fun FfiPlaybackSnapshot.hasTransferableContent(): Boolean =
    !songId.isNullOrBlank() || queueSongIds.isNotEmpty() || queueTracks.isNotEmpty()

/**
 * What the controlled device plays, at the place that it has reached by now. As long as it says
 * nothing that is nothing, never the music that this phone holds itself.
 */
internal fun musicOfControlledDevice(
    snapshot: FfiPlaybackSnapshot?,
    receivedAtWallMs: Long?,
    optimisticRemoteSeek: Pair<Long, Long>?,
    nowMs: Long = System.currentTimeMillis(),
): FfiPlaybackSnapshot {
    snapshot ?: return buildPlaybackSnapshotFromState(
        MediaPlaybackUiState(), 0L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF,
    )
    val interpolatedPosMs = if (optimisticRemoteSeek != null && nowMs - optimisticRemoteSeek.second < 1_500L) {
        if (snapshot.isPlaying) {
            val elapsed = (nowMs - optimisticRemoteSeek.second).coerceAtLeast(0L)
            val dur = snapshot.durationMs.toLong().coerceAtLeast(0L)
            val pos = optimisticRemoteSeek.first + elapsed
            if (dur > 0L) pos.coerceAtMost(dur) else pos
        } else {
            optimisticRemoteSeek.first
        }
    } else {
        interpolateSnapshotPositionMs(
            snapshot = snapshot,
            nowMs = nowMs,
            receivedAtWallMs = receivedAtWallMs,
        )
    }.coerceAtLeast(0L)
    return snapshot.copy(
        positionMs = interpolatedPosMs.toULong(),
        updatedAtMs = nowMs,
        updatedAtUnix = nowMs / 1_000L,
    )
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

internal fun AppUiState.findStarSource(songId: String): FfiTrack? =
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
 * 1. Exact `requestId` match, whatever became of the entry meanwhile.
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
        val byReq = states.entries.firstOrNull { (_, st) -> st.request?.requestId == reqId }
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
    val matched = states.entries.firstOrNull { (_, st) -> st.request.batchId == batchId } ?: return null
    return matched.key to matched.value
}

internal fun normalizeOwnershipToken(raw: String): String =
    raw.trim()
        .lowercase(java.util.Locale.ROOT)
        .replace(Regex("""\s+"""), " ")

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
    remoteTracks: List<FfiOnlineTrackMatch>,
    localAlbum: FfiAlbum?,
): Map<String, String> {
    if (remoteTracks.isEmpty()) return emptyMap()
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
