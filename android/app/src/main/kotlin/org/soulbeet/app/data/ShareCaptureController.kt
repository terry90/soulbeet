package org.soulbeet.app.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import java.util.UUID

data class ShareCaptureUiState(
    val isOpen: Boolean = false,
    val rawText: String = "",
    val isResolving: Boolean = false,
    val resolved: ResolvedShareUrlUi? = null,
    val errorMessage: String? = null,
    val isOfflineError: Boolean = false,
    val isSubmittingAction: Boolean = false,
    val actionStatusMessage: String? = null,
    val pendingSharedTextWhileSignedOut: String? = null,
    /** Opened from Library: a link is pasted instead of shared. */
    val isImport: Boolean = false,
    val isEditingLink: Boolean = false,
    /** Why the link could not be read. */
    val linkFailure: ImportFailure? = null,
    val review: PlaylistReviewUi? = null,
) {
    val fallbackSearchQuery: String
        get() = ShareCaptureController.extractFallbackSearchQuery(rawText)

    /** The link leads to several songs, as far as it tells. */
    val readsPlaylist: Boolean
        get() = isImport || ShareCaptureController.looksLikeCollection(rawText)
}

/** How an import ended. */
data class PlaylistImportEnd(
    val playlistName: String,
    val answer: Result<CommitPlaylistImportResult>,
    /** The sheet was closed or shows something else, so only a notice can still tell. */
    val unseen: Boolean,
)

/**
 * Controller for Android OS Share-Sheet capture ("Send to Soulbeet").
 *
 * Resolves Spotify, YouTube Music, Deezer, ListenBrainz, and MusicBrainz links via
 * `POST /api/share/resolve`, handles signed-out deferral across onboarding, offline refusal,
 * single-track Play Now / Add to Library, and playlist/album import commit.
 */
class ShareCaptureController(
    private val apiClient: SoulbeetApiClient,
) {
    private val _state = MutableStateFlow(ShareCaptureUiState())
    val state: StateFlow<ShareCaptureUiState> = _state.asStateFlow()

    suspend fun handleIncomingSharedText(
        rawText: String,
        config: PersistedAppConfig,
        isImport: Boolean = false,
    ) {
        val trimmed = rawText.trim()
        if (trimmed.isEmpty()) return

        if (!config.isConfigured) {
            _state.update {
                it.copy(pendingSharedTextWhileSignedOut = trimmed)
            }
            return
        }

        if (config.offlineOnly) {
            _state.value = ShareCaptureUiState(
                isOpen = true,
                rawText = trimmed,
                isOfflineError = true,
                isImport = isImport,
            )
            return
        }

        val reading = ShareCaptureUiState(
            isOpen = true,
            rawText = trimmed,
            isResolving = true,
            isImport = isImport,
        )
        _state.value = reading

        val result = apiClient.resolveShareUrl(config, trimmed)
        // A link opened meanwhile, or the same one opened again, has its own answer.
        if (_state.value !== reading) return
        val failure = result.exceptionOrNull()
        val resolved = result.getOrNull()
        if (resolved is ResolvedShareUrlUi.Collection) {
            val review = PlaylistReviewUi(resolved)
            _state.value = reading.copy(isResolving = false, resolved = resolved, review = review)
            val folder = apiClient.hasLibraryFolder(config).getOrNull() ?: return
            updateReview { if (it.collection === resolved) it.copy(hasFolder = folder) else it }
        } else {
            _state.value = reading.copy(
                isResolving = false,
                resolved = resolved,
                linkFailure = failure?.let(ImportFailure::of),
                // A pasted link stays in its field, with the reason under it.
                isEditingLink = isImport && failure != null,
            )
        }
    }

    /** Asks for a link to import from. */
    fun openImport() {
        _state.update {
            ShareCaptureUiState(
                isOpen = true,
                isImport = true,
                isEditingLink = true,
                pendingSharedTextWhileSignedOut = it.pendingSharedTextWhileSignedOut,
            )
        }
    }

    fun editLink() = _state.update {
        if (it.review?.locked == true) {
            it
        } else {
            ShareCaptureUiState(isOpen = true, rawText = it.rawText, isImport = it.isImport, isEditingLink = true)
        }
    }

    fun changeLink(text: String) = _state.update {
        if (it.isEditingLink) it.copy(rawText = text, linkFailure = null) else it
    }

    suspend fun consumePendingAfterSignIn(config: PersistedAppConfig) {
        val pending = _state.value.pendingSharedTextWhileSignedOut ?: return
        _state.update { it.copy(pendingSharedTextWhileSignedOut = null) }
        handleIncomingSharedText(pending, config)
    }

    suspend fun retryResolve(config: PersistedAppConfig) {
        val asked = _state.value
        if (asked.rawText.isNotBlank()) {
            handleIncomingSharedText(asked.rawText, config, asked.isImport)
        }
    }

    /** Null where [isListed] led the listener to the download that is there already. */
    suspend fun addTrackToLibrary(
        config: PersistedAppConfig,
        track: ResolvedShareUrlUi.Track,
        isListed: suspend () -> Boolean,
    ): Result<String>? {
        _state.update { it.copy(isSubmittingAction = true, actionStatusMessage = "Adding to library...") }
        if (isListed()) return null
        val outcome = apiClient.acquireAndPlay(
            config = config,
            artist = track.artist,
            title = track.title,
            album = track.album,
            recordingMbid = track.recordingMbid,
            durationSecs = track.durationSecs,
            preferFast = false,
        )
        return when (outcome) {
            is AcquireAndPlayOutcome.AlreadyOwned -> {
                _state.value = ShareCaptureUiState(isOpen = false)
                Result.success("\"${track.title}\" is already in your library.")
            }
            is AcquireAndPlayOutcome.Started -> {
                _state.value = ShareCaptureUiState(isOpen = false)
                Result.success("Added \"${track.title}\" to downloads. It will appear in your library shortly.")
            }
            is AcquireAndPlayOutcome.Failed -> {
                _state.update {
                    it.copy(
                        isSubmittingAction = false,
                        actionStatusMessage = null,
                        errorMessage = outcome.message,
                    )
                }
                Result.failure(IllegalStateException(outcome.message))
            }
        }
    }

    fun updateReview(change: (PlaylistReviewUi) -> PlaylistReviewUi) = _state.update { state ->
        state.review?.let { state.copy(review = change(it)) } ?: state
    }

    /** Starts the reviewed import, or repeats it when its answer never came. Null when it cannot start. */
    suspend fun importSongs(config: PersistedAppConfig): PlaylistImportEnd? {
        val asked = _state.value
        val importing = asked.review?.importing(UUID.randomUUID().toString()) ?: return null
        val request = importing.sent ?: return null
        if (!_state.compareAndSet(asked, asked.copy(review = importing))) return null
        val answer = apiClient.commitPlaylistImport(config, request)
        val seen = _state.value.review?.sent === request
        updateReview { if (it.sent === request) it.answered(answer) else it }
        return PlaylistImportEnd(request.name, answer, unseen = !seen)
    }

    /** Looks at the library and the folder again and keeps the name and the picks. */
    suspend fun checkReviewAgain(config: PersistedAppConfig) {
        val asked = _state.value.review ?: return
        if (asked.checking || asked.locked) return
        val readsLibrary = asked.blocker == ImportBlocker.LIBRARY_UNCHECKED
        val link = asked.collection
        updateReview { it.copy(checking = true) }
        val folder = apiClient.hasLibraryFolder(config).getOrNull()
        val again = if (readsLibrary) {
            apiClient.resolveShareUrl(config, link.sourceUrl).getOrNull() as? ResolvedShareUrlUi.Collection
        } else {
            null
        }
        updateReview { now ->
            if (now.collection !== link) return@updateReview now
            val checked = now.copy(checking = false, hasFolder = folder ?: now.hasFolder)
            if (again == null) checked else checked.readAgain(again).copy(trouble = null)
        }
    }

    suspend fun retryRefusedSongs(config: PersistedAppConfig) {
        val asked = _state.value
        val review = asked.review?.takeIf { it.stage == ReviewStage.REFUSED } ?: return
        val songs = review.retrying.ifEmpty { return }
        val batchId = review.result?.batchId ?: return
        val retrying = review.copy(stage = ReviewStage.RETRYING, trouble = null)
        if (!_state.compareAndSet(asked, asked.copy(review = retrying))) return
        val answer = apiClient.retryRefusedImports(config, batchId, songs)
        updateReview { if (it.sent === review.sent) it.retried(answer) else it }
    }

    fun dismiss() {
        val pending = _state.value.pendingSharedTextWhileSignedOut
        _state.value = ShareCaptureUiState(
            isOpen = false,
            pendingSharedTextWhileSignedOut = pending,
        )
    }

    companion object {
        private val URL_REGEX = Regex("https?://\\S+|spotify:\\S+", RegexOption.IGNORE_CASE)

        fun extractFallbackSearchQuery(rawText: String): String {
            val cleaned = rawText
                .replace(URL_REGEX, " ")
                .replace(Regex("\\s+"), " ")
                .trim()
                .trim('-', ':', '"', '\'')
                .trim()
            return cleaned.take(120)
        }

        private val COLLECTION_MARKS =
            listOf("/playlist", "/album", "/release", ":playlist:", ":album:", "list=")

        fun looksLikeCollection(rawText: String): Boolean =
            COLLECTION_MARKS.any { rawText.contains(it, ignoreCase = true) }

        fun friendlyPlatformLabel(platform: String): String = when (platform.trim().lowercase()) {
            "spotify" -> "Spotify"
            "you_tube_music", "youtube_music", "youtube" -> "YouTube Music"
            "deezer" -> "Deezer"
            "listen_brainz", "listenbrainz" -> "ListenBrainz"
            "music_brainz", "musicbrainz" -> "MusicBrainz"
            else -> "Shared Link"
        }
    }
}
