package org.soulbeet.app.data

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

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
) {
    val fallbackSearchQuery: String
        get() = ShareCaptureController.extractFallbackSearchQuery(rawText)
}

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
                isResolving = false,
                errorMessage = "Connect to your server to look up shared links.",
                isOfflineError = true,
            )
            return
        }

        _state.value = ShareCaptureUiState(
            isOpen = true,
            rawText = trimmed,
            isResolving = true,
        )

        val result = apiClient.resolveShareUrl(config, trimmed)
        result.fold(
            onSuccess = { resolved ->
                _state.update {
                    if (!it.isOpen || it.rawText != trimmed) {
                        it
                    } else {
                        it.copy(
                            isResolving = false,
                            resolved = resolved,
                            errorMessage = null,
                            isOfflineError = false,
                        )
                    }
                }
            },
            onFailure = { err ->
                _state.update {
                    if (!it.isOpen || it.rawText != trimmed) {
                        it
                    } else {
                        it.copy(
                            isResolving = false,
                            resolved = null,
                            errorMessage = err.localizedMessage
                                ?: "This link looks private or unsupported. Try sharing a public track, album, or playlist from Spotify, YouTube Music, Deezer, or ListenBrainz.",
                            isOfflineError = false,
                        )
                    }
                }
            },
        )
    }

    suspend fun consumePendingAfterSignIn(config: PersistedAppConfig) {
        val pending = _state.value.pendingSharedTextWhileSignedOut ?: return
        _state.update { it.copy(pendingSharedTextWhileSignedOut = null) }
        handleIncomingSharedText(pending, config)
    }

    suspend fun retryResolve(config: PersistedAppConfig) {
        val raw = _state.value.rawText
        if (raw.isNotBlank()) {
            handleIncomingSharedText(raw, config)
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

    suspend fun importCollection(
        config: PersistedAppConfig,
        playlistName: String,
        collection: ResolvedShareUrlUi.Collection,
    ): Result<CommitPlaylistImportResult> {
        val cleanName = playlistName.trim().ifBlank { collection.title.ifBlank { "Shared Playlist" } }
        _state.update { it.copy(isSubmittingAction = true, actionStatusMessage = "Importing playlist...") }
        val result = apiClient.commitPlaylistImport(
            config = config,
            playlistName = cleanName,
            tracks = collection.tracks,
        )
        return result.fold(
            onSuccess = { commit ->
                _state.value = ShareCaptureUiState(isOpen = false)
                Result.success(commit)
            },
            onFailure = { err ->
                _state.update {
                    it.copy(
                        isSubmittingAction = false,
                        actionStatusMessage = null,
                        errorMessage = err.localizedMessage ?: "Could not import playlist.",
                    )
                }
                Result.failure(err)
            },
        )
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
