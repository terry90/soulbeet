package org.soulbeet.app.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.flow.updateAndGet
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
    /** The last import with songs that could not start, until they started or the listener is done with it. */
    val kept: KeptImportUi? = null,
    /** [kept] as it was when the sheet opened, so its line has its place from then on or not at all. */
    val offered: KeptImportUi? = null,
    /** The import dismissed last on this sheet, for Undo to give back. */
    val dismissed: KeptImportUi? = null,
    /** The review or the link that was put aside when the result of [kept] was opened. */
    val waiting: ShareCaptureUiState? = null,
    /** Tells the links read apart, so that a late answer for an earlier one is dropped. */
    val lookup: Long = 0,
) {
    val fallbackSearchQuery: String
        get() = ShareCaptureController.extractFallbackSearchQuery(rawText)

    /** A review waits behind the closed sheet. */
    val isPutAside: Boolean
        get() = !isOpen && review != null

    /** The review was not imported yet, or its import still runs. */
    internal val hasOpenReview: Boolean
        get() = review?.stage == ReviewStage.CHOOSING || review?.stage == ReviewStage.IMPORTING

    /** The link leads to several songs, as far as it tells. */
    val readsPlaylist: Boolean
        get() = isImport || ShareCaptureController.looksLikeCollection(rawText)
}

/** How an import ended. */
data class PlaylistImportEnd(
    val playlistName: String,
    val answer: Result<CommitPlaylistImportResult>,
    val failure: ImportFailure?,
    /** The sheet was closed or shows something else, so only a notice can still tell. */
    val unseen: Boolean,
    /** Its songs that could not start. */
    val kept: KeptImportUi? = null,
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

    /** Counts the listeners signed in, so that nothing of one is kept for the next. */
    private var session = 0
    private var lookups = 0L

    /** Replaces all but what outlives the sheet. */
    private fun show(new: ShareCaptureUiState) = _state.update {
        new.copy(kept = it.kept, pendingSharedTextWhileSignedOut = it.pendingSharedTextWhileSignedOut)
    }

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

        val before = _state.value
        val aside = if (before.isPutAside) before else before.waiting?.takeIf { it.hasOpenReview }
        if (aside?.rawText == trimmed) {
            show(aside.openAgain(isImport, config.offlineOnly))
            return
        }

        if (config.offlineOnly) {
            show(ShareCaptureUiState(isOpen = true, rawText = trimmed, isOfflineError = true, isImport = isImport))
            return
        }

        val lookup = ++lookups
        // The line about an earlier import keeps its place when the link comes back to its field.
        val offered = before.offered.takeIf { isImport }
        val dismissed = before.dismissed.takeIf { isImport }
        show(
            ShareCaptureUiState(
                isOpen = true,
                rawText = trimmed,
                isResolving = true,
                isImport = isImport,
                offered = offered,
                dismissed = dismissed,
                lookup = lookup,
            ),
        )

        val result = apiClient.resolveShareUrl(config, trimmed)
        val resolved = result.getOrNull()
        val review = (resolved as? ResolvedShareUrlUi.Collection)?.let(::PlaylistReviewUi)
        // Only songs can be imported, so a pasted link to anything else is a wrong one.
        val isWrong = isImport && resolved is ResolvedShareUrlUi.Track
        val failure = if (isWrong) ImportFailure.UNUSABLE else result.exceptionOrNull()?.let(ImportFailure::of)
        val shown = _state.updateAndGet {
            // A link opened meanwhile, or the same one opened again, has its own answer.
            if (it.lookup != lookup) {
                it
            } else {
                it.copy(
                    isResolving = false,
                    resolved = resolved.takeUnless { isWrong },
                    review = review,
                    linkFailure = failure,
                    // A pasted link stays in its field, with the reason under it.
                    isEditingLink = isImport && failure != null,
                )
            }
        }
        if (review == null || shown.lookup != lookup) return
        val folder = apiClient.hasLibraryFolder(config).getOrNull() ?: return
        updateReview({ it.collection === review.collection }) { it.withFolder(folder) }
    }

    /** Asks for a link to import from, or goes on with the review or the link that was put aside. */
    fun openImport(offlineOnly: Boolean = false) {
        val now = _state.value
        if (now.isPutAside) {
            show(now.openAgain(isImport = true, offlineOnly))
            return
        }
        val aside = now.takeIf { !it.isOpen && it.isEditingLink }
        show(
            ShareCaptureUiState(
                isOpen = true,
                rawText = aside?.rawText.orEmpty(),
                isImport = true,
                isEditingLink = true,
                linkFailure = aside?.linkFailure,
                offered = now.kept,
            ),
        )
    }

    private fun ShareCaptureUiState.openAgain(isImport: Boolean, offlineOnly: Boolean) =
        copy(isOpen = true, isImport = isImport, review = review?.copy(isOffline = offlineOnly))

    fun editLink() {
        val now = _state.value
        if (now.review?.locked == true) return
        show(
            ShareCaptureUiState(
                isOpen = true,
                rawText = now.rawText,
                isImport = now.isImport,
                isEditingLink = true,
                offered = now.offered,
                dismissed = now.dismissed,
            ),
        )
    }

    /** Shows what became of the import that is kept. What the listener was at waits behind it. */
    fun openKept(offlineOnly: Boolean = false) {
        val now = _state.value
        val kept = now.kept ?: return
        val isAtLink = now.isEditingLink && now.rawText.isNotBlank()
        show(
            ShareCaptureUiState(
                isOpen = true,
                rawText = kept.collection.sourceUrl,
                isImport = true,
                review = PlaylistReviewUi(
                    collection = kept.collection,
                    isOffline = offlineOnly,
                    stage = ReviewStage.RESULT,
                    result = kept.result,
                ),
                waiting = if (now.hasOpenReview || isAtLink) now.copy(waiting = null) else now.waiting,
            ),
        )
    }

    fun dropKept() = _state.update { it.copy(kept = null, dismissed = it.kept) }

    fun bringBackKept() = _state.update { it.copy(kept = it.kept ?: it.dismissed, dismissed = null) }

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
        onStarted: suspend (AcquireAndPlayOutcome.Started) -> Unit = {},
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
            playNow = false,
        )
        return when (outcome) {
            is AcquireAndPlayOutcome.AlreadyOwned -> {
                dismiss()
                Result.success("\"${track.title}\" is already in your library.")
            }
            is AcquireAndPlayOutcome.Started -> {
                onStarted(outcome)
                dismiss()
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

    /** Changes the review that [isMeant], also while it waits behind the result of another import. */
    private fun updateReview(isMeant: (PlaylistReviewUi) -> Boolean, change: (PlaylistReviewUi) -> PlaylistReviewUi) =
        _state.update { state ->
            val waiting = state.waiting
            when {
                state.review?.let(isMeant) == true -> state.copy(review = change(state.review))
                waiting?.review?.let(isMeant) == true ->
                    state.copy(waiting = waiting.copy(review = change(waiting.review)))
                else -> state
            }
        }

    /**
     * Starts the reviewed import, or repeats it when its answer never came. Null when it cannot start.
     * @param hasPlaylist whether the listener has a playlist of a name.
     */
    suspend fun importSongs(
        config: PersistedAppConfig,
        hasPlaylist: (String) -> Boolean = { false },
    ): PlaylistImportEnd? {
        val listener = session
        val asked = _state.value
        val importing = asked.review?.importing(UUID.randomUUID().toString(), hasPlaylist) ?: return null
        val request = importing.sent ?: return null
        if (!_state.compareAndSet(asked, asked.copy(review = importing))) return null
        val answer = apiClient.commitPlaylistImport(config, request)
        if (session != listener) return null
        val ended = importing.answered(answer)
        val shown = _state.updateAndGet { now ->
            val isOwn = now.review?.sent === request
            // Put aside, it only comes back when there is something left to do.
            val review = if (isOwn) ended.takeIf { now.isOpen || it.result == null } else now.review
            val waiting = now.waiting?.let { aside ->
                when {
                    aside.review?.sent !== request -> aside
                    ended.result == null -> aside.copy(review = ended)
                    else -> null
                }
            }
            val refused = ended.refusedImport
            now.copy(
                review = review,
                waiting = waiting,
                kept = refused ?: now.kept,
                dismissed = now.dismissed.takeIf { refused == null },
            )
        }
        val seen = shown.isOpen && shown.review?.sent === request
        return PlaylistImportEnd(request.name, answer, ended.trouble, unseen = !seen, kept = ended.refusedImport)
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
        updateReview({ it.collection === link }) { now ->
            val checked = (if (folder == null) now else now.withFolder(folder)).copy(checking = false)
            if (again == null) checked else checked.readAgain(again).copy(trouble = null)
        }
    }

    /** Returns the songs that are still refused when only a notice can tell of them. */
    suspend fun retryRefusedSongs(config: PersistedAppConfig): KeptImportUi? {
        val listener = session
        val asked = _state.value
        val review = asked.review?.takeIf { it.stage == ReviewStage.REFUSED && !it.isOffline } ?: return null
        val songs = review.retrying.ifEmpty { return null }
        val batchId = review.result?.batchId ?: return null
        val retrying = review.copy(stage = ReviewStage.RETRYING, trouble = null, stillRefused = 0)
        if (!_state.compareAndSet(asked, asked.copy(review = retrying))) return null
        val answer = apiClient.retryRefusedImports(config, batchId, songs)
        if (session != listener) return null
        val shown = _state.updateAndGet { now ->
            val isShown = now.review?.result?.batchId == batchId
            val learn = { kept: KeptImportUi ->
                val isIt = kept.result.batchId == batchId
                if (isIt) kept.copy(result = kept.result.learn(answer)).takeIf { it.result.refused > 0 } else kept
            }
            now.copy(
                review = if (isShown) now.review?.retried(answer) else now.review,
                kept = now.kept?.let(learn),
                dismissed = now.dismissed?.let(learn),
            )
        }
        val seen = shown.isOpen && shown.review?.result?.batchId == batchId
        return shown.kept?.takeIf { !seen && it.result.batchId == batchId }
    }

    /** Closes the sheet for good. What waited behind the result of an import is put aside again. */
    fun dismiss() = show(_state.value.waiting?.copy(isOpen = false) ?: ShareCaptureUiState())

    /** Closes the sheet. A link stays, and a review with its name and ticks, until another link is opened. */
    fun putAside() {
        val now = _state.value
        if (now.hasOpenReview || now.isEditingLink) {
            _state.update { it.copy(isOpen = false) }
        } else {
            dismiss()
        }
    }

    /** The listener signed out. */
    fun forget() {
        session++
        _state.update {
            ShareCaptureUiState(pendingSharedTextWhileSignedOut = it.pendingSharedTextWhileSignedOut)
        }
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
