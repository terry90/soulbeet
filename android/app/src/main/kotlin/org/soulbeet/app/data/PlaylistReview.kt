package org.soulbeet.app.data

import org.soulbeet.app.SessionRenewalUnavailable
import java.io.IOException
import java.net.ConnectException
import java.net.NoRouteToHostException
import java.net.UnknownHostException

/** Why a step of an import did not work, for the app to say in the listener's language. */
enum class ImportFailure {
    /** Nothing came back, so the server may or may not have done it. */
    NO_ANSWER,

    /** The server was not reached, so it has done nothing. */
    UNREACHABLE,
    UNUSABLE,
    GONE,
    SERVICE_AWAY,
    NAME_TAKEN,

    /** The name is taken by the playlist that a request without an answer has made. */
    ALREADY_THERE,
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
            "unknown_handle", "expired_handle", "playlist_not_found", "playlist_not_editable" -> GONE
            "metadata_unavailable", "metadata_not_found", "metadata_rate_limited" -> SERVICE_AWAY
            "playlist_name_taken" -> NAME_TAKEN
            "folder_required" -> FOLDER_REQUIRED
            "navidrome_unreachable", "navidrome_auth_failed", "navidrome_not_linked",
            "navidrome_circuit_open", "navidrome_refused",
            -> LIBRARY_AWAY
            else -> OTHER
        }

        fun of(error: Throwable): ImportFailure = when {
            error is PlaylistImportException -> error.failure
            error is SessionRenewalUnavailable || error.sentNothing() -> UNREACHABLE
            error is IOException -> NO_ANSWER
            else -> OTHER
        }

        /** An earlier attempt of the same call may have been sent. The client keeps it as suppressed. */
        private fun Throwable.sentNothing(): Boolean =
            (this is UnknownHostException || this is ConnectException || this is NoRouteToHostException) &&
                suppressed.all { it.sentNothing() }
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
    /** A try of the same name had no answer, so it may have made the playlist. */
    val isAfterLost: Boolean = false,
    /** The listener had a playlist of this name before the first try. */
    val hadName: Boolean = false,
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

    /** Takes in the answer to a second try. */
    fun learn(answer: Result<List<ImportOutcomeUi>>): PlaylistImportResultUi = answer.fold(
        onSuccess = ::take,
        onFailure = {
            // The server no longer keeps where the songs belong.
            if (ImportFailure.of(it) != ImportFailure.GONE) {
                this
            } else {
                copy(refusedSongs = refusedSongs.map { song -> song.copy(canRetry = false) })
            }
        },
    )

    private fun take(outcomes: List<ImportOutcomeUi>): PlaylistImportResultUi = outcomes.fold(this) { result, outcome ->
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

/** An import with songs that could not start. */
data class KeptImportUi(
    val collection: ResolvedShareUrlUi.Collection,
    val result: PlaylistImportResultUi,
)

enum class ReviewStage { CHOOSING, IMPORTING, RESULT, REFUSED, RETRYING }

/** What has to change before the import can start. */
enum class ImportBlocker { OFFLINE, LIBRARY_UNCHECKED, FOLDER, NAME, NAME_TAKEN, NO_SONGS }

/** What the picked songs mean. Each song counts once. */
data class ReviewTotals(
    val inLibrary: Int = 0,
    val toDownload: Int = 0,
    /** Songs with a similar version in the library, to look at before importing. */
    val toCheck: Int = 0,
    val unchecked: Int = 0,
)

/** The songs behind a link, which are picked, and what became of them. */
data class PlaylistReviewUi(
    val collection: ResolvedShareUrlUi.Collection,
    val name: String = collection.title,
    val chosen: Set<Int> = collection.tracks.map { it.index }.toSet(),
    /** Whether the listener has a folder for new songs, once known. */
    val hasFolder: Boolean? = null,
    /** Offline Only is on. */
    val isOffline: Boolean = false,
    val stage: ReviewStage = ReviewStage.CHOOSING,
    /** The library or the folder is being checked again. */
    val checking: Boolean = false,
    /** What went wrong last, until something changes. */
    val trouble: ImportFailure? = null,
    /** The request sent last. */
    val sent: PlaylistImportRequest? = null,
    /**
     * The last request nothing came back for, until its name has an answer. Repeated as it is while
     * the review still asks for the same.
     */
    val lost: PlaylistImportRequest? = null,
    val result: PlaylistImportResultUi? = null,
    /** The positions picked to try again. */
    val again: Set<Int> = emptySet(),
    /** How many songs the last try refused once more. */
    val stillRefused: Int = 0,
) {
    /** An import is running, its answer never came or it was made before, so nothing may change. */
    val locked: Boolean
        get() = (stage != ReviewStage.CHOOSING && stage != ReviewStage.REFUSED) ||
            trouble == ImportFailure.NO_ANSWER || trouble == ImportFailure.ALREADY_THERE

    val blocker: ImportBlocker?
        get() = when {
            isOffline -> ImportBlocker.OFFLINE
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
                track.matchStatus == "fuzzy" -> totals.copy(toCheck = totals.toCheck + 1)
                else -> totals.copy(toDownload = totals.toDownload + 1)
            }
        }

    /** The songs that could not start, for the app to keep when the sheet goes. */
    val refusedImport: KeptImportUi?
        get() = result?.takeIf { it.refusedSongs.isNotEmpty() }?.let { KeptImportUi(collection, it) }

    /**
     * Something changed, so what went wrong before no longer holds. Before the import only looking
     * at the library again tells whether that answers, and only another name is free.
     */
    private fun troubleOver(): PlaylistReviewUi = copy(
        trouble = trouble.takeIf {
            stage == ReviewStage.CHOOSING && (it == ImportFailure.LIBRARY_AWAY || it == ImportFailure.NAME_TAKEN)
        },
        stillRefused = 0,
    )

    fun rename(to: String): PlaylistReviewUi {
        if (locked) return this
        val isOther = to.trim() != name.trim()
        val now = troubleOver()
        return now.copy(name = to, trouble = now.trouble.takeUnless { isOther && it == ImportFailure.NAME_TAKEN })
    }

    fun toggle(index: Int): PlaylistReviewUi = when {
        locked -> this
        stage == ReviewStage.REFUSED -> troubleOver().copy(again = again.flip(index))
        else -> troubleOver().copy(chosen = chosen.flip(index))
    }

    /** Picks every song, or none when some are picked. */
    fun toggleAll(): PlaylistReviewUi = when {
        locked -> this
        stage == ReviewStage.REFUSED -> troubleOver().copy(again = if (again.isEmpty()) retryable() else emptySet())
        else -> troubleOver().copy(
            chosen = if (chosen.isEmpty()) collection.tracks.map { it.index }.toSet() else emptySet(),
        )
    }

    fun openRefused(): PlaylistReviewUi =
        if (stage == ReviewStage.RESULT) troubleOver().copy(stage = ReviewStage.REFUSED, again = retryable()) else this

    fun backToResult(): PlaylistReviewUi =
        if (stage == ReviewStage.REFUSED) troubleOver().copy(stage = ReviewStage.RESULT) else this

    fun withFolder(found: Boolean): PlaylistReviewUi = copy(
        hasFolder = found,
        trouble = trouble.takeUnless { found && it == ImportFailure.FOLDER_REQUIRED },
    )

    /**
     * The review with its import running, or null when it cannot start.
     * @param hasPlaylist whether the listener has a playlist of a name.
     */
    fun importing(newId: String, hasPlaylist: (String) -> Boolean = { false }): PlaylistReviewUi? {
        if (stage != ReviewStage.CHOOSING || blocker != null || checking) return null
        if (trouble == ImportFailure.ALREADY_THERE) return null
        val asked = name.trim()
        val tracks = collection.tracks.filter { it.index in chosen }
        val before = lost?.takeIf { it.name == asked }
        val request = before?.takeIf { it.tracks == tracks }?.copy(isAfterLost = true) ?: PlaylistImportRequest(
            id = newId,
            name = asked,
            comment = "Imported from ${ShareCaptureController.friendlyPlatformLabel(collection.platform)} (${collection.sourceUrl})",
            tracks = tracks,
            isAfterLost = before != null,
            hadName = before?.hadName ?: hasPlaylist(asked),
        )
        return copy(stage = ReviewStage.IMPORTING, trouble = null, sent = request)
    }

    fun answered(answer: Result<CommitPlaylistImportResult>): PlaylistReviewUi = answer.fold(
        onSuccess = {
            copy(stage = ReviewStage.RESULT, result = PlaylistImportResultUi.of(it, sent?.tracks.orEmpty()), lost = null)
        },
        onFailure = {
            val failure = importFailure(it)
            copy(
                stage = ReviewStage.CHOOSING,
                trouble = failure,
                lost = when (failure) {
                    ImportFailure.NO_ANSWER -> sent
                    ImportFailure.NAME_TAKEN, ImportFailure.ALREADY_THERE -> null
                    else -> lost
                },
                hasFolder = if (failure == ImportFailure.FOLDER_REQUIRED) false else hasFolder,
            )
        },
    )

    /** An answer is read against a try before it that had none, which may have worked. */
    private fun importFailure(error: Throwable): ImportFailure {
        val failure = ImportFailure.of(error)
        return when {
            sent?.isAfterLost != true -> failure
            failure == ImportFailure.UNREACHABLE -> ImportFailure.NO_ANSWER
            failure == ImportFailure.NAME_TAKEN && !sent.hadName -> ImportFailure.ALREADY_THERE
            else -> failure
        }
    }

    /** The refused songs picked to try again. */
    val retrying: List<RefusedSongUi>
        get() = result?.refusedSongs.orEmpty().filter { it.canRetry && it.position in again }

    /** The answer can also come after the result was closed and opened again. */
    fun retried(answer: Result<List<ImportOutcomeUi>>): PlaylistReviewUi = answer.fold(
        onSuccess = { outcomes ->
            val next = result?.learn(answer)
            val left = next?.refusedSongs.orEmpty()
            copy(
                result = next,
                stage = if (left.isEmpty() || stage == ReviewStage.RESULT) ReviewStage.RESULT else ReviewStage.REFUSED,
                again = again intersect left.map { it.position }.toSet(),
                trouble = null,
                stillRefused = outcomes.count { it.status == ImportOutcomeStatus.REFUSED },
            )
        },
        onFailure = {
            copy(
                stage = if (stage == ReviewStage.RESULT) stage else ReviewStage.REFUSED,
                trouble = ImportFailure.of(it),
                result = result?.learn(answer),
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
