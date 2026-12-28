package org.soulbeet.app.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.AppUiState
import org.soulbeet.app.ContainerDetailUi
import org.soulbeet.app.ContainerKind
import org.soulbeet.app.ShareHistoryUiState
import org.soulbeet.app.ShareSheetUiState
import org.soulbeet.app.ShareTarget
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiShareTracksRequest
import org.soulbeet.core.FfiShareTracksResponse
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import java.time.Instant
import java.time.LocalDateTime
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.concurrent.atomic.AtomicLong

/**
 * Coordinates track and album sharing, share history and the account preferences read together in My Library.
 *
 * Keeps generation guards, in-flight job cancellation, optimistic toggle rollback, and server error
 * extraction isolated from [org.soulbeet.app.MainViewModel] so all sharing state transitions can be
 * verified deterministically in JVM unit tests without Android runtime dependencies.
 */
internal class ShareController(
    private val scope: CoroutineScope,
    private val readState: () -> AppUiState,
    private val updateState: ((AppUiState) -> AppUiState) -> Unit,
    private val coreProvider: () -> CoreClient?,
    private val onNotice: (message: String, isError: Boolean) -> Unit,
    private val ioDispatcher: () -> CoroutineDispatcher = { Dispatchers.IO },
    /** Other settings read by the same GET. The completion receives whether the request succeeded. */
    private val beginSettingsRead: (CoreClient) -> (Boolean) -> Unit = { {} },
) {
    private val shareSheetGen = AtomicLong(0L)
    private val shareHistoryGen = AtomicLong(0L)
    private val preferencesGen = AtomicLong(0L)

    private var recipientsJob: Job? = null
    private var submitJob: Job? = null
    private var historyJob: Job? = null
    private var preferencesCore: CoreClient? = null
    private var preferencesLoadJob: Job? = null
    private var preferencesSaveJob: Job? = null
    private var preferencesRefreshPending = false

    private fun isOfflineOnly(): Boolean {
        val stateOffline = readState().config.offlineOnly
        val coreOffline = coreProvider()?.isOfflineOnly() == true
        return stateOffline || coreOffline
    }

    fun openShareTrack(track: FfiTrack) {
        if (track.isDiscovery || track.id.isBlank()) return
        if (isOfflineOnly()) {
            onNotice(OFFLINE_SHARE_MESSAGE, true)
            return
        }
        val target = ShareTarget.Track(
            songId = track.id,
            title = track.title,
            artist = track.artistName,
            album = track.albumName.takeIf { it.isNotBlank() },
        )
        openShareSheet(target)
    }

    fun openShareAlbum(detail: ContainerDetailUi) {
        if (detail.kind != ContainerKind.ALBUM || detail.id.isBlank() || !detail.tracks.any { !it.isDiscovery }) return
        if (isOfflineOnly()) {
            onNotice(OFFLINE_SHARE_MESSAGE, true)
            return
        }
        val artist = detail.tracks.firstOrNull()?.artistName?.takeIf { it.isNotBlank() }
            ?: detail.subtitle.substringBefore(" · ").trim().takeIf { it.isNotBlank() }
        val target = ShareTarget.Album(
            albumId = detail.id,
            title = detail.title,
            artist = artist,
            trackCount = detail.tracks.size,
        )
        openShareSheet(target)
    }

    private fun openShareSheet(target: ShareTarget) {
        recipientsJob?.cancel()
        submitJob?.cancel()
        val gen = shareSheetGen.incrementAndGet()
        updateState {
            it.copy(
                shareSheet = ShareSheetUiState(
                    target = target,
                    isLoadingRecipients = true,
                ),
            )
        }
        loadRecipients(gen, target)
    }

    fun closeShareSheet() {
        recipientsJob?.cancel()
        recipientsJob = null
        submitJob?.cancel()
        submitJob = null
        shareSheetGen.incrementAndGet()
        updateState { it.copy(shareSheet = null) }
    }

    fun retryLoadShareRecipients() {
        val current = readState().shareSheet ?: return
        if (current.isSubmitting || current.result != null) return
        if (isOfflineOnly()) {
            updateState { state ->
                val sheet = state.shareSheet ?: return@updateState state
                state.copy(
                    shareSheet = sheet.copy(
                        isLoadingRecipients = false,
                        recipientsError = OFFLINE_SHARE_MESSAGE,
                    ),
                )
            }
            return
        }
        recipientsJob?.cancel()
        val gen = shareSheetGen.incrementAndGet()
        updateState { state ->
            val sheet = state.shareSheet ?: return@updateState state
            state.copy(
                shareSheet = sheet.copy(
                    isLoadingRecipients = true,
                ),
            )
        }
        loadRecipients(gen, current.target)
    }

    private fun loadRecipients(gen: Long, target: ShareTarget) {
        val core = coreProvider()
        if (core == null) {
            if (shareSheetGen.get() == gen) {
                updateState { state ->
                    val sheet = state.shareSheet ?: return@updateState state
                    state.copy(
                        shareSheet = sheet.copy(
                            isLoadingRecipients = false,
                            recipientsError = "Not connected to Soulbeet.",
                        ),
                    )
                }
            }
            return
        }

        val (songId, albumId) = when (target) {
            is ShareTarget.Track -> target.songId to null
            is ShareTarget.Album -> null to target.albumId
        }

        recipientsJob = scope.launch {
            try {
                val check = withContext(ioDispatcher()) {
                    core.checkShareTarget(songId = songId, albumId = albumId)
                }
                if (shareSheetGen.get() != gen) return@launch
                val shareableCount = check.shareableTrackCount.toInt()
                val unshareableCount = check.unshareableTrackCount.toInt()
                val validIds = if (shareableCount > 0) {
                    check.recipients
                        .filter { !it.alreadyHasAll() }
                        .mapTo(HashSet()) { it.userId }
                } else {
                    emptySet()
                }
                updateState { state ->
                    val sheet = state.shareSheet ?: return@updateState state
                    state.copy(
                        shareSheet = sheet.copy(
                            recipients = check.recipients,
                            selectedRecipientIds = sheet.selectedRecipientIds.intersect(validIds),
                            isLoadingRecipients = false,
                            recipientsError = null,
                            shareableTrackCount = shareableCount,
                            unshareableTrackCount = unshareableCount,
                            blockedReason = check.blockedReason,
                            blockedMessage = check.blockedMessage,
                        ),
                    )
                }
            } catch (ce: CancellationException) {
                throw ce
            } catch (t: Throwable) {
                if (shareSheetGen.get() != gen) return@launch
                val msg = formatShareError(t)
                updateState { state ->
                    val sheet = state.shareSheet ?: return@updateState state
                    state.copy(
                        shareSheet = sheet.copy(
                            selectedRecipientIds = emptySet(),
                            isLoadingRecipients = false,
                            recipientsError = msg,
                        ),
                    )
                }
            }
        }
    }

    fun toggleShareRecipient(userId: String) {
        updateState { state ->
            val sheet = state.shareSheet ?: return@updateState state
            if (sheet.isSubmitting || sheet.result != null || sheet.shareableTrackCount == 0) {
                return@updateState state
            }
            val recipient = sheet.recipients.firstOrNull { it.userId == userId }
                ?: return@updateState state
            if (recipient.alreadyHasAll()) return@updateState state
            val next = if (userId in sheet.selectedRecipientIds) {
                sheet.selectedRecipientIds - userId
            } else {
                sheet.selectedRecipientIds + userId
            }
            state.copy(
                shareSheet = sheet.copy(
                    selectedRecipientIds = next,
                    submitError = null,
                ),
            )
        }
    }

    fun selectAllShareRecipients() {
        updateState { state ->
            val sheet = state.shareSheet ?: return@updateState state
            if (sheet.isSubmitting || sheet.result != null || sheet.shareableTrackCount == 0) {
                return@updateState state
            }
            state.copy(
                shareSheet = sheet.copy(
                    selectedRecipientIds = sheet.recipients
                        .filter { !it.alreadyHasAll() }
                        .mapTo(LinkedHashSet()) { it.userId },
                    submitError = null,
                ),
            )
        }
    }

    fun clearShareRecipients() {
        updateState { state ->
            val sheet = state.shareSheet ?: return@updateState state
            if (sheet.isSubmitting || sheet.result != null) return@updateState state
            state.copy(
                shareSheet = sheet.copy(
                    selectedRecipientIds = emptySet(),
                    submitError = null,
                ),
            )
        }
    }

    fun submitShare() {
        val sheet = readState().shareSheet ?: return
        if (
            sheet.isLoadingRecipients ||
            sheet.isSubmitting ||
            sheet.result != null ||
            sheet.shareableTrackCount == 0
        ) {
            return
        }
        val orderedRecipients = sheet.recipients
            .filter { !it.alreadyHasAll() && it.userId in sheet.selectedRecipientIds }
            .map { it.userId }
        if (orderedRecipients.isEmpty()) return
        if (isOfflineOnly()) {
            updateState { state ->
                val cur = state.shareSheet ?: return@updateState state
                state.copy(shareSheet = cur.copy(submitError = OFFLINE_SHARE_MESSAGE))
            }
            onNotice(OFFLINE_SHARE_MESSAGE, true)
            return
        }
        val core = coreProvider()
        if (core == null) {
            val msg = "Not connected to Soulbeet."
            updateState { state ->
                val cur = state.shareSheet ?: return@updateState state
                state.copy(shareSheet = cur.copy(submitError = msg))
            }
            onNotice(msg, true)
            return
        }

        val gen = shareSheetGen.get()

        val request = when (val target = sheet.target) {
            is ShareTarget.Track -> FfiShareTracksRequest(
                songIds = listOf(target.songId),
                albumId = null,
                recipientUserIds = orderedRecipients,
                dryRun = false,
            )
            is ShareTarget.Album -> FfiShareTracksRequest(
                songIds = emptyList(),
                albumId = target.albumId,
                recipientUserIds = orderedRecipients,
                dryRun = false,
            )
        }

        updateState { state ->
            val cur = state.shareSheet ?: return@updateState state
            state.copy(
                shareSheet = cur.copy(
                    isSubmitting = true,
                    submitError = null,
                ),
            )
        }

        submitJob?.cancel()
        submitJob = scope.launch {
            try {
                val response = withContext(ioDispatcher()) { core.shareTracks(request) }
                if (shareSheetGen.get() != gen) return@launch
                updateState { state ->
                    val cur = state.shareSheet ?: return@updateState state
                    state.copy(
                        shareSheet = cur.copy(
                            isSubmitting = false,
                            submitError = null,
                            result = response,
                        ),
                    )
                }
                val (noticeMsg, isError) = summarizeShareOutcome(response)
                onNotice(noticeMsg, isError)
            } catch (ce: CancellationException) {
                throw ce
            } catch (t: Throwable) {
                if (shareSheetGen.get() != gen) return@launch
                val msg = formatShareError(t)
                updateState { state ->
                    val cur = state.shareSheet ?: return@updateState state
                    state.copy(
                        shareSheet = cur.copy(
                            isSubmitting = false,
                            submitError = msg,
                        ),
                    )
                }
                onNotice(msg, true)
            }
        }
    }

    fun openShareHistory() {
        val currentDirection = readState().shareHistory.direction
        loadShareHistory(
            direction = currentDirection,
            openSheet = true,
            clearEntriesOnDirectionChange = false,
        )
    }

    fun closeShareHistory() {
        historyJob?.cancel()
        historyJob = null
        shareHistoryGen.incrementAndGet()
        updateState { state ->
            state.copy(
                shareHistory = state.shareHistory.copy(
                    isOpen = false,
                    isLoading = false,
                ),
            )
        }
    }

    fun setShareHistoryDirection(direction: FfiShareDirection) {
        loadShareHistory(
            direction = direction,
            openSheet = false,
            clearEntriesOnDirectionChange = true,
        )
    }

    fun refreshShareHistory() {
        loadShareHistory(
            direction = readState().shareHistory.direction,
            openSheet = false,
            clearEntriesOnDirectionChange = false,
        )
    }

    private fun loadShareHistory(
        direction: FfiShareDirection,
        openSheet: Boolean,
        clearEntriesOnDirectionChange: Boolean,
    ) {
        historyJob?.cancel()
        val gen = shareHistoryGen.incrementAndGet()

        // Not a failure: the sheet says itself that the mode is on.
        val offline = isOfflineOnly()
        val core = if (offline) null else coreProvider()
        val immediateError = if (core == null && !offline) "Not connected to Soulbeet." else null

        updateState { state ->
            val directionChanged = clearEntriesOnDirectionChange && state.shareHistory.direction != direction
            // What went wrong stays on screen while the same list is tried again.
            val lastError = state.shareHistory.error.takeUnless { openSheet || directionChanged || offline }
            state.copy(
                shareHistory = state.shareHistory.copy(
                    isOpen = if (openSheet) true else state.shareHistory.isOpen,
                    direction = direction,
                    entries = if (directionChanged) emptyList() else state.shareHistory.entries,
                    isLoading = core != null,
                    error = immediateError ?: lastError,
                    offline = offline,
                ),
            )
        }

        if (core == null) return

        historyJob = scope.launch {
            try {
                val page = withContext(ioDispatcher()) {
                    core.getShareHistory(
                        direction = direction,
                        limit = HISTORY_PAGE_LIMIT,
                        offset = 0u,
                    )
                }
                if (shareHistoryGen.get() != gen) return@launch
                updateState { state ->
                    state.copy(
                        shareHistory = state.shareHistory.copy(
                            entries = page.entries,
                            isLoading = false,
                            error = null,
                        ),
                    )
                }
            } catch (ce: CancellationException) {
                throw ce
            } catch (t: Throwable) {
                if (shareHistoryGen.get() != gen) return@launch
                val msg = formatShareError(t)
                updateState { state ->
                    state.copy(
                        shareHistory = state.shareHistory.copy(
                            isLoading = false,
                            error = msg,
                        ),
                    )
                }
            }
        }
    }

    fun loadLibraryPreferences() {
        if (readState().run { acceptSharesSaving || wordTimingSaving }) {
            preferencesRefreshPending = true
            return
        }
        preferencesRefreshPending = false
        preferencesCore = null
        preferencesLoadJob?.cancel()
        val gen = preferencesGen.incrementAndGet()
        if (isOfflineOnly()) {
            updateState {
                it.copy(
                    libraryPreferencesLoading = false,
                    libraryPreferencesError = null,
                )
            }
            return
        }
        val core = coreProvider()
        if (core == null) {
            updateState {
                it.copy(
                    libraryPreferencesLoading = false,
                    libraryPreferencesError = "Not connected to Soulbeet.",
                )
            }
            return
        }
        updateState {
            it.copy(
                libraryPreferencesLoading = true,
                libraryPreferencesError = null,
            )
        }

        val finish = beginSettingsRead(core)
        preferencesLoadJob = scope.launch {
            try {
                val preferences = withContext(ioDispatcher()) { core.getLibraryPreferences() }
                if (preferencesGen.get() != gen || coreProvider() !== core) return@launch
                preferencesCore = core
                updateState {
                    it.copy(
                        acceptShares = preferences.acceptShares,
                        lrclibWordTiming = preferences.lrclibWordTiming,
                        wordTimingProblem = null,
                        libraryPreferencesLoading = false,
                        libraryPreferencesError = null,
                    )
                }
            } catch (ce: CancellationException) {
                throw ce
            } catch (t: Throwable) {
                if (preferencesGen.get() != gen || coreProvider() !== core) return@launch
                val msg = formatShareError(t)
                updateState {
                    it.copy(
                        libraryPreferencesLoading = false,
                        libraryPreferencesError = msg,
                    )
                }
                finish(false)
                return@launch
            }
            finish(true)
        }
    }

    fun setAcceptShares(enabled: Boolean) {
        if (isOfflineOnly()) {
            onNotice("Updating share settings requires a connection to Soulbeet.", true)
            return
        }
        val stateSnapshot = readState()
        if (stateSnapshot.acceptSharesSaving || stateSnapshot.wordTimingSaving ||
            stateSnapshot.libraryPreferencesLoading || stateSnapshot.libraryPreferencesError != null
        ) return
        val core = coreProvider()
        if (core == null) {
            onNotice("Not connected to Soulbeet.", true)
            return
        }

        val previous = stateSnapshot.acceptShares
        preferencesLoadJob?.cancel()
        preferencesSaveJob?.cancel()
        val gen = preferencesGen.incrementAndGet()

        updateState {
            it.copy(
                acceptShares = enabled,
                libraryPreferencesLoading = false,
                acceptSharesSaving = true,
                libraryPreferencesError = null,
            )
        }

        preferencesSaveJob = scope.launch {
            try {
                val persisted = withContext(ioDispatcher()) { core.setAcceptShares(enabled) }
                if (preferencesGen.get() != gen || coreProvider() !== core) return@launch
                updateState {
                    it.copy(
                        acceptShares = persisted,
                        acceptSharesSaving = false,
                        libraryPreferencesError = null,
                    )
                }
                onNotice(
                    if (persisted) "Incoming shares enabled" else "Incoming shares disabled",
                    false,
                )
            } catch (ce: CancellationException) {
                throw ce
            } catch (t: Throwable) {
                if (preferencesGen.get() != gen || coreProvider() !== core) return@launch
                updateState {
                    it.copy(
                        acceptShares = previous,
                        acceptSharesSaving = false,
                    )
                }
                onNotice(formatShareError(t), true)
            }
            if (preferencesRefreshPending) loadLibraryPreferences()
        }
    }

    fun setLrclibWordTiming(enabled: Boolean) {
        val state = readState()
        val previous = state.lrclibWordTiming ?: return
        if (previous == enabled || state.libraryPreferencesLoading ||
            state.wordTimingSaving || state.acceptSharesSaving || isOfflineOnly()
        ) return
        // Only the session that reported support for this preference can change it.
        val core = preferencesCore ?: return
        if (coreProvider() !== core) return
        val gen = preferencesGen.incrementAndGet()
        updateState { it.copy(wordTimingSaving = true) }
        preferencesSaveJob = scope.launch {
            val result = try {
                Result.success(withContext(ioDispatcher()) { core.setLrclibWordTiming(enabled) })
            } catch (ce: CancellationException) {
                throw ce
            } catch (t: Throwable) {
                Result.failure(t)
            }
            if (preferencesGen.get() != gen || coreProvider() !== core) return@launch
            // A lost reply leaves the switch unknown. Retry reads the account before another choice.
            updateState {
                it.copy(
                    lrclibWordTiming = result.getOrNull(),
                    wordTimingSaving = false,
                    wordTimingProblem = result.exceptionOrNull()?.let { problem -> SettingNotSaved.of(problem) },
                )
            }
            if (preferencesRefreshPending) loadLibraryPreferences()
        }
    }

    fun onEnterOfflineMode() {
        cancelAll()
        updateState { state ->
            state.copy(
                shareSheet = null,
                shareHistory = state.shareHistory.copy(isLoading = false, offline = true),
                acceptShares = if (state.acceptSharesSaving) null else state.acceptShares,
                lrclibWordTiming = if (state.wordTimingSaving) null else state.lrclibWordTiming,
                wordTimingSaving = false,
                wordTimingProblem = null,
                libraryPreferencesLoading = false,
                acceptSharesSaving = false,
                libraryPreferencesError = null,
            )
        }
    }

    fun onReturnOnline() {
        if (readState().shareHistory.isOpen) {
            refreshShareHistory()
        }
        if (readState().showSettingsSheet) {
            loadLibraryPreferences()
        }
    }

    fun cancelAll() {
        recipientsJob?.cancel()
        recipientsJob = null
        submitJob?.cancel()
        submitJob = null
        historyJob?.cancel()
        historyJob = null
        preferencesLoadJob?.cancel()
        preferencesLoadJob = null
        preferencesRefreshPending = false
        preferencesCore = null
        preferencesSaveJob?.cancel()
        preferencesSaveJob = null
        shareSheetGen.incrementAndGet()
        shareHistoryGen.incrementAndGet()
        preferencesGen.incrementAndGet()
    }

    fun reset() {
        cancelAll()
        updateState {
            it.copy(
                shareSheet = null,
                shareHistory = ShareHistoryUiState(),
                acceptShares = null,
                lrclibWordTiming = null,
                wordTimingSaving = false,
                wordTimingProblem = null,
                libraryPreferencesLoading = false,
                acceptSharesSaving = false,
                libraryPreferencesError = null,
            )
        }
    }

    companion object {
        const val OFFLINE_SHARE_MESSAGE = "Sharing requires a connection to Soulbeet."
        private const val HISTORY_PAGE_LIMIT: UInt = 50u
    }
}

internal fun summarizeShareOutcome(response: FfiShareTracksResponse): Pair<String, Boolean> {
    val shared = response.sharedCount
    val existing = response.alreadyInLibraryCount
    val failed = response.failedCount
    return when {
        failed > 0uL && shared == 0uL && existing == 0uL ->
            "Share failed ($failed failed)" to true
        failed > 0uL ->
            "Shared $shared, $failed failed" to true
        shared > 0uL && existing > 0uL ->
            "Shared $shared, $existing already in library" to false
        shared > 0uL -> {
            val noun = if (shared == 1uL) "track" else "tracks"
            "Shared $shared $noun" to false
        }
        existing > 0uL ->
            "Already in recipient library" to false
        else ->
            "Share completed" to false
    }
}

private const val MAX_PLAIN_TEXT_ERROR_LENGTH = 200

internal fun formatShareError(error: Throwable): String = when (error) {
    is FfiException.ServerHttp -> {
        extractServerJsonMessage(error.body)
            ?: extractSafePlainTextError(error.body)
            ?: "Server error (HTTP ${error.status})"
    }
    is FfiException.Offline -> error.detail.ifBlank { ShareController.OFFLINE_SHARE_MESSAGE }
    is FfiException.InvalidInput -> error.detail.ifBlank { "Invalid share request." }
    is FfiException.Http -> error.detail.ifBlank { "Network error while contacting Soulbeet." }
    is FfiException.NotConfigured -> "Soulbeet session is not configured."
    else -> error.localizedMessage?.takeIf { it.isNotBlank() } ?: "Unable to complete share request."
}

private fun extractSafePlainTextError(body: String): String? {
    val trimmed = body.trim()
    if (trimmed.isEmpty()) return null
    if (trimmed.startsWith("{") || trimmed.startsWith("[") || trimmed.startsWith("<")) return null
    val lower = trimmed.lowercase(Locale.ROOT)
    if (lower.contains("<html") || lower.contains("<!doctype")) return null
    return if (trimmed.length > MAX_PLAIN_TEXT_ERROR_LENGTH) {
        trimmed.take(MAX_PLAIN_TEXT_ERROR_LENGTH)
    } else {
        trimmed
    }
}

/**
 * Extracts a JSON string value for `"message"` (or `"error"`) without relying on Android's
 * `org.json.JSONObject` stub so it behaves identically on Android and pure JVM unit tests.
 */
internal fun extractServerJsonMessage(body: String): String? {
    val trimmed = body.trim()
    if (!trimmed.startsWith("{")) return null
    for (key in listOf("message", "error")) {
        val extracted = extractJsonStringField(trimmed, key)
        if (!extracted.isNullOrBlank()) return extracted
    }
    return null
}

private fun extractJsonStringField(json: String, fieldName: String): String? {
    val pattern = Regex(""""${Regex.escape(fieldName)}"\s*:\s*"((?:[^"\\]|\\.)*)"""")
    val match = pattern.find(json) ?: return null
    val raw = match.groupValues[1]
    val sb = StringBuilder(raw.length)
    var i = 0
    while (i < raw.length) {
        val ch = raw[i]
        if (ch == '\\' && i + 1 < raw.length) {
            when (val next = raw[i + 1]) {
                '"' -> { sb.append('"'); i += 2 }
                '\\' -> { sb.append('\\'); i += 2 }
                '/' -> { sb.append('/'); i += 2 }
                'n' -> { sb.append('\n'); i += 2 }
                'r' -> { sb.append('\r'); i += 2 }
                't' -> { sb.append('\t'); i += 2 }
                'u' -> {
                    if (i + 5 < raw.length) {
                        val hex = raw.substring(i + 2, i + 6)
                        val code = hex.toIntOrNull(16)
                        if (code != null) {
                            sb.append(code.toChar())
                            i += 6
                        } else {
                            sb.append(ch)
                            i++
                        }
                    } else {
                        sb.append(ch)
                        i++
                    }
                }
                else -> { sb.append(next); i += 2 }
            }
        } else {
            sb.append(ch)
            i++
        }
    }
    return sb.toString()
}

internal fun FfiShareRecipient.alreadyHasAll(): Boolean {
    val owned = ownedTrackCount ?: return false
    val total = totalTrackCount ?: return false
    return total > 0u && owned >= total
}

internal fun FfiShareRecipient.hasPartial(): Boolean {
    val owned = ownedTrackCount ?: return false
    val total = totalTrackCount ?: return false
    return owned > 0u && owned < total
}

private val SHARE_TIMESTAMP_FORMATTER: DateTimeFormatter =
    DateTimeFormatter.ofPattern("MMM d, yyyy · HH:mm", Locale.US)

internal enum class ShareScanStatusTone {
    SUCCESS,
    WARNING,
    ERROR,
    NEUTRAL,
}

internal fun formatShareScanStatus(status: String): Pair<String, ShareScanStatusTone> {
    return when (val trimmed = status.trim()) {
        "completed" ->
            "Navidrome library scan completed. Shared tracks are ready." to ShareScanStatusTone.SUCCESS
        "no_scan_account" ->
            "Shared on disk. Navidrome will detect the new tracks on its next scan (no admin scan account configured)." to ShareScanStatusTone.WARNING
        "timed_out" ->
            "Navidrome scan is still running. Shared tracks will appear shortly." to ShareScanStatusTone.WARNING
        "failed" ->
            "Shared on disk, but the Navidrome scan failed. Run a manual scan in Navidrome." to ShareScanStatusTone.ERROR
        else ->
            "Library scan status: $trimmed" to ShareScanStatusTone.NEUTRAL
    }
}

internal fun formatShareLinkMode(mode: String): String = when (mode.trim().lowercase(Locale.ROOT)) {
    "hardlink" -> "hardlink (0 B)"
    "reflink" -> "reflink (0 B)"
    "copy" -> "copy"
    else -> mode.trim().lowercase(Locale.ROOT)
}

internal fun formatShareTimestamp(raw: String, zoneId: ZoneId = ZoneId.systemDefault()): String {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return ""
    val normalized = trimmed.replace(' ', 'T')
    val instant = runCatching { OffsetDateTime.parse(trimmed).toInstant() }.getOrNull()
        ?: runCatching { OffsetDateTime.parse(normalized).toInstant() }.getOrNull()
        ?: runCatching { Instant.parse(trimmed) }.getOrNull()
        ?: runCatching { LocalDateTime.parse(normalized).toInstant(ZoneOffset.UTC) }.getOrNull()
        ?: return trimmed
    return SHARE_TIMESTAMP_FORMATTER.format(instant.atZone(zoneId))
}
