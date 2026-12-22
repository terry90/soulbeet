package org.soulbeet.app.data

import java.io.IOException

/** Why a step of an import did not work, for the app to say in the listener's language. */
enum class ImportFailure {
    /** Nothing came back, so the server may or may not have done it. */
    NO_ANSWER,
    UNUSABLE,
    GONE,
    SERVICE_AWAY,
    NAME_TAKEN,
    FOLDER_REQUIRED,
    LIBRARY_AWAY,
    OTHER,
    ;

    /** Another link is needed: trying this one again gives the same answer. */
    val isLinkWrong: Boolean get() = this == UNUSABLE || this == GONE

    companion object {
        /** A proxy in front of the server answers for it when it gave up waiting. */
        fun of(status: Int, code: String?): ImportFailure = when (code) {
            null -> if (status == 408 || status in 502..504 || status in 520..524) NO_ANSWER else OTHER
            "invalid_input" -> UNUSABLE
            "unknown_handle", "expired_handle" -> GONE
            "metadata_unavailable", "metadata_not_found", "metadata_rate_limited" -> SERVICE_AWAY
            "playlist_name_taken" -> NAME_TAKEN
            "folder_required" -> FOLDER_REQUIRED
            "navidrome_unreachable", "navidrome_auth_failed", "navidrome_not_linked",
            "navidrome_circuit_open", "navidrome_refused",
            -> LIBRARY_AWAY
            else -> OTHER
        }

        fun of(error: Throwable): ImportFailure = when (error) {
            is PlaylistImportException -> error.failure
            is IOException -> NO_ANSWER
            else -> OTHER
        }
    }
}

class PlaylistImportException(val failure: ImportFailure) : IOException(failure.name)

enum class ImportRefusal { DOWNLOAD_LIMIT, LIBRARY_CHECK, OTHER }

enum class ImportOutcomeStatus { IN_LIBRARY, QUEUED, ALREADY_RUNNING, REFUSED, UNKNOWN }

/** What became of the song at [position] of an import. */
data class ImportOutcomeUi(
    val position: Int,
    val status: ImportOutcomeStatus,
    val reason: ImportRefusal? = null,
    val canRetry: Boolean = false,
)

/** One press of Import. The same [id] gets the same import, however often it is sent. */
data class PlaylistImportRequest(
    val id: String,
    val name: String,
    val comment: String,
    val tracks: List<SharePreviewTrackUi>,
)

/** A song that could not start, at its position in the import. */
data class RefusedSongUi(
    val position: Int,
    val track: SharePreviewTrackUi,
    val reason: ImportRefusal,
    val canRetry: Boolean,
)

/** What became of an import, kept right while refused songs are tried again. */
data class PlaylistImportResultUi(
    val batchId: String?,
    val playlistName: String,
    val owned: Int,
    val queued: Int,
    val running: Int,
    val refused: Int,
    /** Empty when the server says how many, but not which. */
    val refusedSongs: List<RefusedSongUi> = emptyList(),
) {
    val started: Int get() = owned + queued + running
    val total: Int get() = started + refused
    val canRetry: Boolean get() = refusedSongs.any { it.canRetry }

    fun take(outcomes: List<ImportOutcomeUi>): PlaylistImportResultUi = outcomes.fold(this) { result, outcome ->
        if (result.refusedSongs.none { it.position == outcome.position }) return@fold result
        if (outcome.status == ImportOutcomeStatus.REFUSED) {
            return@fold result.copy(
                refusedSongs = result.refusedSongs.map {
                    if (it.position != outcome.position) {
                        it
                    } else {
                        it.copy(reason = outcome.reason ?: ImportRefusal.OTHER, canRetry = outcome.canRetry)
                    }
                },
            )
        }
        result.copy(
            owned = result.owned + if (outcome.status == ImportOutcomeStatus.IN_LIBRARY) 1 else 0,
            running = result.running + if (outcome.status == ImportOutcomeStatus.ALREADY_RUNNING) 1 else 0,
            queued = result.queued +
                if (outcome.status == ImportOutcomeStatus.QUEUED || outcome.status == ImportOutcomeStatus.UNKNOWN) 1 else 0,
            refused = result.refused - 1,
            refusedSongs = result.refusedSongs.filter { it.position != outcome.position },
        )
    }

    companion object {
        fun of(answer: CommitPlaylistImportResult, picked: List<SharePreviewTrackUi>) = PlaylistImportResultUi(
            batchId = answer.batchId,
            playlistName = answer.playlistName,
            owned = answer.alreadyInLibrary,
            queued = answer.queuedForDownload,
            running = answer.alreadyRunning,
            refused = answer.refused,
            refusedSongs = answer.outcomes
                .filter { it.status == ImportOutcomeStatus.REFUSED && it.position in picked.indices }
                .map {
                    RefusedSongUi(
                        position = it.position,
                        track = picked[it.position],
                        reason = it.reason ?: ImportRefusal.OTHER,
                        canRetry = it.canRetry && answer.batchId != null,
                    )
                },
        )
    }
}

enum class ReviewStage { CHOOSING, IMPORTING, RESULT, REFUSED, RETRYING }

/** What has to change before the import can start. */
enum class ImportBlocker { LIBRARY_UNCHECKED, FOLDER, NAME, NAME_TAKEN, NO_SONGS }

/** What the picked songs mean. A possible match is one of [toDownload]. */
data class ReviewTotals(
    val inLibrary: Int = 0,
    val toDownload: Int = 0,
    val possible: Int = 0,
    val unchecked: Int = 0,
)

/** The songs behind a link, which are picked, and what became of them. */
data class PlaylistReviewUi(
    val collection: ResolvedShareUrlUi.Collection,
    val name: String = collection.title,
    val chosen: Set<Int> = collection.tracks.map { it.index }.toSet(),
    /** Whether the listener has a folder for new songs, once known. */
    val hasFolder: Boolean? = null,
    val stage: ReviewStage = ReviewStage.CHOOSING,
    /** The library or the folder is being checked again. */
    val checking: Boolean = false,
    /** What went wrong last, until something changes. */
    val trouble: ImportFailure? = null,
    /** The request sent last, repeated as it is when nothing came back. */
    val sent: PlaylistImportRequest? = null,
    val result: PlaylistImportResultUi? = null,
    /** The positions picked to try again. */
    val again: Set<Int> = emptySet(),
) {
    /** An import is running or its answer never came, so nothing may change. */
    val locked: Boolean
        get() = (stage != ReviewStage.CHOOSING && stage != ReviewStage.REFUSED) || trouble == ImportFailure.NO_ANSWER

    val blocker: ImportBlocker?
        get() = when {
            !collection.libraryChecked || trouble == ImportFailure.LIBRARY_AWAY -> ImportBlocker.LIBRARY_UNCHECKED
            hasFolder == false -> ImportBlocker.FOLDER
            name.isBlank() -> ImportBlocker.NAME
            trouble == ImportFailure.NAME_TAKEN -> ImportBlocker.NAME_TAKEN
            chosen.isEmpty() -> ImportBlocker.NO_SONGS
            else -> null
        }

    val totals: ReviewTotals
        get() = collection.tracks.filter { it.index in chosen }.fold(ReviewTotals()) { totals, track ->
            when {
                track.lookupFailed -> totals.copy(unchecked = totals.unchecked + 1)
                track.matchStatus == "in_library" -> totals.copy(inLibrary = totals.inLibrary + 1)
                track.matchStatus == "fuzzy" ->
                    totals.copy(toDownload = totals.toDownload + 1, possible = totals.possible + 1)
                else -> totals.copy(toDownload = totals.toDownload + 1)
            }
        }

    fun rename(to: String): PlaylistReviewUi = if (locked) {
        this
    } else {
        copy(name = to, trouble = trouble.takeIf { it != ImportFailure.NAME_TAKEN })
    }

    fun toggle(index: Int): PlaylistReviewUi = when {
        locked -> this
        stage == ReviewStage.REFUSED -> copy(again = again.flip(index))
        else -> copy(chosen = chosen.flip(index))
    }

    /** Picks every song, or none when some are picked. */
    fun toggleAll(): PlaylistReviewUi = when {
        locked -> this
        stage == ReviewStage.REFUSED -> copy(again = if (again.isEmpty()) retryable() else emptySet())
        else -> copy(chosen = if (chosen.isEmpty()) collection.tracks.map { it.index }.toSet() else emptySet())
    }

    fun openRefused(): PlaylistReviewUi =
        if (stage == ReviewStage.RESULT) copy(stage = ReviewStage.REFUSED, again = retryable(), trouble = null) else this

    fun backToResult(): PlaylistReviewUi =
        if (stage == ReviewStage.REFUSED) copy(stage = ReviewStage.RESULT, trouble = null) else this

    /** The review with its import running, or null when it cannot start. */
    fun importing(newId: String): PlaylistReviewUi? {
        if (stage != ReviewStage.CHOOSING || blocker != null || checking) return null
        val request = sent.takeIf { trouble == ImportFailure.NO_ANSWER } ?: PlaylistImportRequest(
            id = newId,
            name = name.trim(),
            comment = "Imported from ${ShareCaptureController.friendlyPlatformLabel(collection.platform)} (${collection.sourceUrl})",
            tracks = collection.tracks.filter { it.index in chosen },
        )
        return copy(stage = ReviewStage.IMPORTING, trouble = null, sent = request)
    }

    fun answered(answer: Result<CommitPlaylistImportResult>): PlaylistReviewUi = answer.fold(
        onSuccess = {
            copy(stage = ReviewStage.RESULT, result = PlaylistImportResultUi.of(it, sent?.tracks.orEmpty()))
        },
        onFailure = {
            val failure = ImportFailure.of(it)
            copy(
                stage = ReviewStage.CHOOSING,
                trouble = failure,
                hasFolder = if (failure == ImportFailure.FOLDER_REQUIRED) false else hasFolder,
            )
        },
    )

    /** The refused songs picked to try again. */
    val retrying: List<RefusedSongUi>
        get() = result?.refusedSongs.orEmpty().filter { it.canRetry && it.position in again }

    fun retried(answer: Result<List<ImportOutcomeUi>>): PlaylistReviewUi = answer.fold(
        onSuccess = { outcomes ->
            val next = result?.take(outcomes)
            val left = next?.refusedSongs.orEmpty()
            copy(
                result = next,
                stage = if (left.isEmpty()) ReviewStage.RESULT else ReviewStage.REFUSED,
                again = again intersect left.map { it.position }.toSet(),
                trouble = null,
            )
        },
        onFailure = {
            val failure = ImportFailure.of(it)
            val kept = result?.refusedSongs.orEmpty()
            copy(
                stage = ReviewStage.REFUSED,
                trouble = failure,
                // The server no longer keeps where the songs belong.
                result = result?.copy(
                    refusedSongs = if (failure == ImportFailure.GONE) kept.map { song -> song.copy(canRetry = false) } else kept,
                ),
            )
        },
    )

    /** The same link read again: what was left out stays out, songs that are new are picked. */
    fun readAgain(new: ResolvedShareUrlUi.Collection): PlaylistReviewUi {
        val leftOut = collection.tracks.eachTime().filterKeys { it.index !in chosen }.values.toSet()
        return copy(
            collection = new,
            chosen = new.tracks.eachTime().filterValues { it !in leftOut }.keys.map { it.index }.toSet(),
        )
    }

    private fun retryable(): Set<Int> =
        result?.refusedSongs.orEmpty().filter { it.canRetry }.map { it.position }.toSet()
}

private fun Set<Int>.flip(index: Int): Set<Int> = if (index in this) this - index else this + index

/** The second time a playlist lists a song is its own. */
private fun List<SharePreviewTrackUi>.eachTime(): Map<SharePreviewTrackUi, Triple<String, String, Int>> {
    val seen = mutableMapOf<Pair<String, String>, Int>()
    return associateWith { track ->
        val times = seen.merge(track.artist to track.title, 1, Int::plus) ?: 1
        Triple(track.artist, track.title, times)
    }
}
