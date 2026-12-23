package org.soulbeet.app

import org.soulbeet.app.data.LibraryImportActions
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.core.FfiImportBar
import org.soulbeet.core.FfiImportCard
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportDetails
import org.soulbeet.core.FfiImportMode
import org.soulbeet.core.FfiImportReason
import org.soulbeet.core.FfiImportRefusal
import org.soulbeet.core.FfiImportSent
import org.soulbeet.core.FfiImportSong
import org.soulbeet.core.FfiImportStatus
import org.soulbeet.core.FfiLibraryImports
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiOpenSongs
import org.soulbeet.core.FfiSolvedSong
import org.soulbeet.core.FfiTransferAction

internal fun importSong(
    title: String,
    reason: FfiImportReason = FfiImportReason.NO_MATCH,
    main: FfiTransferAction = FfiTransferAction.CHOOSE_MATCH,
    menu: List<FfiTransferAction> = listOf(
        FfiTransferAction.MATCH_AGAIN,
        FfiTransferAction.CURRENT_TAGS,
        FfiTransferAction.DETAILS,
        FfiTransferAction.REMOVE_FROM_LIST,
    ),
    files: Int = 1,
    readyInMs: ULong? = null,
    sent: FfiImportSent? = null,
    choices: FfiMatchChoices = matches(kind = FfiMatchKind.TRACK),
) = FfiImportSong(
    id = title, title = title, isAlbum = files > 1, files = files.toULong(), reason = reason, main = main, menu = menu,
    readyInMs = readyInMs, choices = choices, sent = sent,
    sourcePath = "/music/Incoming/$title.flac", said = "In the words of the server", output = null,
)

internal fun failedSong(title: String, readyInMs: ULong? = null, sent: FfiImportSent? = null) = importSong(
    title = title,
    reason = FfiImportReason.LOOKUP_DOWN,
    main = FfiTransferAction.TRY_AGAIN,
    menu = listOf(
        FfiTransferAction.CHOOSE_MATCH,
        FfiTransferAction.CURRENT_TAGS,
        FfiTransferAction.DETAILS,
        FfiTransferAction.REMOVE_FROM_LIST,
    ),
    readyInMs = readyInMs,
    sent = sent,
)

internal fun openSongs(
    kind: FfiOpenKind,
    song: FfiImportSong?,
    needsMatch: Int = 0,
    failed: Int = 0,
    place: Int = 1,
    turning: Boolean? = null,
    loadRefused: FfiImportRefusal? = null,
    isStale: Boolean = false,
    waitsForAnother: Boolean = false,
) = FfiOpenSongs(
    kind, needsMatch.toULong(), failed.toULong(), song, place.toULong(), turning, loadRefused, isStale, waitsForAnother,
)

internal fun importCard(
    status: FfiImportStatus = FfiImportStatus.RUNNING,
    open: FfiOpenSongs? = null,
    from: String = "Incoming",
    done: Int = 8,
    total: Int = 12,
    imported: Int = 6,
    skipped: Int = 0,
    alreadyIndexed: Int = 0,
    asked: FfiImportControl? = null,
    isRegisterOnly: Boolean = false,
    turn: Int = 0,
): FfiImportCard {
    val isOver = status in listOf(FfiImportStatus.COMPLETED, FfiImportStatus.CANCELLED, FfiImportStatus.FAILED)
    return FfiImportCard(
        id = "import-$from", from = from, to = "library", started = null, status = status,
        done = done.toULong(), total = total.toULong(),
        bar = FfiImportBar((100 * done / total).toUByte(), moves = status == FfiImportStatus.RUNNING)
            .takeIf { !isOver || open != null },
        imported = imported.toULong(), skipped = skipped.toULong(), alreadyIndexed = alreadyIndexed.toULong(),
        control = when {
            isOver -> null
            status == FfiImportStatus.PAUSED -> FfiImportControl.RESUME
            else -> FfiImportControl.PAUSE
        },
        canCancel = !isOver, asked = asked, isRegisterOnly = isRegisterOnly,
        open = open, turn = turn.toUInt(),
        details = FfiImportDetails(
            mode = FfiImportMode.TAG_AND_ORGANIZE, started = "2026-12-22 09:41:00", units = total.toULong(),
            files = 1204uL, from = "/music/Incoming", to = "/music/library",
            error = "No such file or directory".takeIf { status == FfiImportStatus.FAILED },
        ),
    )
}

internal fun libraryImports(
    vararg cards: FfiImportCard,
    openSongs: Int = cards.sumOf { ((it.open?.needsMatch ?: 0uL) + (it.open?.failed ?: 0uL)).toInt() },
    isHeld: Boolean = false,
    isOffline: Boolean = false,
    refused: FfiImportRefusal? = null,
    isRefreshing: Boolean = false,
    solved: FfiSolvedSong? = null,
    isLoading: Boolean = false,
) = FfiLibraryImports(
    isLoading, refused, isRefreshing, isHeld || refused != null, isOffline, cards.toList(), openSongs.toUInt(),
    solved,
)

/** A song of the import from Incoming that was dealt with. */
internal fun solvedSong(title: String, nth: Int = 1, isImported: Boolean = true) =
    FfiSolvedSong(nth.toUInt(), importId = "import-Incoming", songId = title, title = title, isImported = isImported)

/** Notes what is asked of the imports, and has [draft] keep what is chosen for a song. */
internal class AskedOfImports(
    private val asked: MutableList<String>,
    private val draft: (song: String, (MatchDraft?) -> MatchDraft?) -> Unit = { _, _ -> },
) : LibraryImportActions {
    override fun show(isShown: Boolean) {
        asked += "show $isShown"
    }

    override fun control(card: FfiImportCard, control: FfiImportControl) {
        asked += "$control ${card.from}"
    }

    override fun showKind(card: FfiImportCard, kind: FfiOpenKind) {
        asked += "$kind ${card.from}"
    }

    override fun turn(card: FfiImportCard, forward: Boolean) {
        asked += if (forward) "next" else "previous"
    }

    override fun readAgain(card: FfiImportCard) {
        asked += "read ${card.from}"
    }

    override fun refresh() {
        asked += "refresh"
    }

    override fun findMatches(card: FfiImportCard, song: FfiImportSong) =
        draft(song.id) { it?.refill(song.choices) ?: MatchDraft.of(song.choices) }

    override fun editMatches(song: FfiImportSong, change: (MatchDraft) -> MatchDraft) =
        draft(song.id) { it?.let(change) }

    override fun import(card: FfiImportCard, song: FfiImportSong, choice: FfiImportChoice) {
        asked += "import ${song.title} $choice"
    }

    override fun remove(card: FfiImportCard, song: FfiImportSong) {
        asked += "remove ${song.title}"
    }
}
