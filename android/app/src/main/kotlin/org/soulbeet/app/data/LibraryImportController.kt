package org.soulbeet.app.data

import androidx.annotation.StringRes
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.ui.components.pressHeldMs
import org.soulbeet.core.FfiImportCard
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportRefusal
import org.soulbeet.core.FfiImportSong
import org.soulbeet.core.FfiLibraryImports
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.core.FfiSolvedSong
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SessionSignInRequired

/** Why the server refused what was asked of [importId] while the import or its song was [about] this. */
data class LibraryImportRefusal(val importId: String, val about: Enum<*>, val reason: String)

/** The imports of folders into the library, as the sheet shows them. */
data class LibraryImportsUiState(
    /** What still goes on or needs its listener, newest first. */
    val cards: List<FfiImportCard> = emptyList(),
    val isLoading: Boolean = false,
    /** Why they could not be read. The [cards] beside it were known before. */
    val refused: FfiImportRefusal? = null,
    val isRefreshing: Boolean = false,
    /** How many songs of all imports need their listener. */
    val openSongs: Int = 0,
    /** What is shown is old, so nothing on it may be changed. */
    val isHeld: Boolean = false,
    val isOffline: Boolean = false,
    /** When this came, on the clock that nobody sets. */
    val cameAtMs: Long = 0,
    /** By the id of the import or the song. */
    val refusals: Map<String, LibraryImportRefusal> = emptyMap(),
    /** What its listener chose and typed for a song, by its id. */
    val drafts: Map<String, MatchDraft> = emptyMap(),
    /** The last song that was dealt with here. */
    val solved: FfiSolvedSong? = null,
) {
    /** While the connection is gone, the sheet says that. */
    val couldNotRead: Boolean get() = refused != null && !isOffline

    /** Whether there is anything to say about imports. */
    val isThere: Boolean get() = cards.isNotEmpty() || couldNotRead

    /** What is refused is about the import or the song as it was then. */
    fun refusal(card: FfiImportCard): String? = refusals[card.id]?.takeIf { it.about == card.status }?.reason

    fun refusal(song: FfiImportSong): String? = refusals[song.id]?.takeIf { it.about == song.reason }?.reason
}

internal fun AppUiState.withLibraryImports(imports: FfiLibraryImports?, nowMs: Long): AppUiState {
    if (imports == null || config.offlineOnly) return copy(libraryImports = LibraryImportsUiState())
    val listed = imports.cards.map { it.id }
    val gone = setOfNotNull(imports.solved?.takeIf { it != libraryImports.solved }?.songId)
    val needsListener = imports.cards.any { it.open != null }
    return copy(
        libraryImports = LibraryImportsUiState(
            cards = imports.cards,
            isLoading = imports.isLoading,
            refused = imports.refused,
            isRefreshing = imports.isRefreshing,
            openSongs = imports.openSongs.toInt(),
            isHeld = imports.isHeld,
            isOffline = imports.isOffline,
            cameAtMs = nowMs,
            refusals = libraryImports.refusals.filterValues { it.importId in listed } - gone,
            drafts = if (needsListener) libraryImports.drafts - gone else emptyMap(),
            solved = imports.solved,
        ),
    )
}

/** What a listener asks of the library imports. */
interface LibraryImportActions {
    /** Whether the cards are on the screen. Only then their songs are read. */
    fun show(isShown: Boolean)

    /** Asks the server for the imports again. */
    fun refresh()

    fun control(card: FfiImportCard, control: FfiImportControl)

    fun showKind(card: FfiImportCard, kind: FfiOpenKind)

    /** To the song after the one shown, or the one before it. */
    fun turn(card: FfiImportCard, forward: Boolean)

    fun readAgain(card: FfiImportCard)

    /** Puts the matches of a song beside what was chosen and typed for it before. */
    fun findMatches(card: FfiImportCard, song: FfiImportSong)

    fun editMatches(song: FfiImportSong, change: (MatchDraft) -> MatchDraft)

    fun import(card: FfiImportCard, song: FfiImportSong, choice: FfiImportChoice)

    /** Takes a song off the list. No file is touched. */
    fun remove(card: FfiImportCard, song: FfiImportSong)
}

class LibraryImportController(
    private val scope: CoroutineScope,
    private val readState: () -> AppUiState,
    private val updateState: ((AppUiState) -> AppUiState) -> Unit,
    private val coreProvider: () -> CoreClient?,
    private val text: (Int) -> String,
    /** Told why, when the card that asked is out of sight. */
    private val onRefused: (reason: String) -> Unit,
    /** Told what became of the last song, when no card is left to say it. */
    private val onSolved: (FfiSolvedSong) -> Unit,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val prepare: suspend (CoreClient) -> Unit = {},
) : LibraryImportActions {
    private var sheetGeneration = 0L

    /** What the core knows now. */
    fun update(imports: FfiLibraryImports?, nowMs: Long) {
        val before = readState().libraryImports
        updateState { it.withLibraryImports(imports, nowMs) }
        val state = readState()
        val solved = state.libraryImports.solved?.takeIf { it != before.solved } ?: return
        val isLast = before.cards.isNotEmpty() && state.libraryImports.cards.isEmpty()
        if (isLast && state.showTransfersSheet) onSolved(solved)
    }

    // These synchronous calls schedule native requests. A pending read must not reopen a
    // sheet that closed or outlive the account that requested it.
    private fun read(send: (CoreClient) -> Unit) {
        val core = coreProvider() ?: return
        val opened = sheetGeneration
        fun current() = opened == sheetGeneration && coreProvider() === core && !core.isOfflineOnly()
        scope.launch {
            if (!current()) return@launch
            try {
                prepare(core)
            } catch (e: CancellationException) {
                throw e
            } catch (_: SessionSignInRequired) {
                return@launch
            } catch (_: Exception) {
                if (current()) onRefused(text(R.string.errors_server_unreachable))
                return@launch
            }
            if (current()) send(core)
        }
    }

    override fun show(isShown: Boolean) {
        if (isShown) {
            read { it.showLibraryImports(true) }
        } else {
            sheetGeneration++
            coreProvider()?.showLibraryImports(false)
        }
    }

    override fun refresh() = read { it.refreshLibraryImports() }

    override fun control(card: FfiImportCard, control: FfiImportControl) =
        ask(card, card.id, card.status) { core, heldMs -> core.controlLibraryImport(card.id, control, heldMs) }

    override fun showKind(card: FfiImportCard, kind: FfiOpenKind) = read { it.showImportKind(card.id, kind) }

    override fun turn(card: FfiImportCard, forward: Boolean) = read { it.turnImportSong(card.id, forward) }

    override fun readAgain(card: FfiImportCard) = read { it.readImportSongsAgain(card.id) }

    override fun findMatches(card: FfiImportCard, song: FfiImportSong) = updateState {
        it.withImports {
            val old = drafts[song.id]
            val draft = old?.refill(song.choices) ?: MatchDraft.of(song.choices)
            val isPickGone = old?.picked != null && draft.picked == null
            val gone = LibraryImportRefusal(card.id, song.reason, text(R.string.downloads_refused_match))
            copy(
                drafts = drafts + (song.id to draft),
                refusals = if (isPickGone) refusals + (song.id to gone) else refusals,
            )
        }
    }

    /** Something else was chosen or typed, so the last answer is not about it. */
    override fun editMatches(song: FfiImportSong, change: (MatchDraft) -> MatchDraft) = updateState {
        it.withImports {
            val old = drafts[song.id] ?: return@withImports this
            val new = change(old)
            copy(
                drafts = drafts + (song.id to new),
                refusals = if (new.importsTheSameAs(old)) refusals else refusals - song.id,
            )
        }
    }

    override fun import(card: FfiImportCard, song: FfiImportSong, choice: FfiImportChoice) {
        editMatches(song) { it.copy(asked = ImportWay.of(choice)) }
        ask(card, song.id, song.reason) { core, heldMs -> core.importLibrarySong(card.id, song.id, choice, heldMs) }
    }

    override fun remove(card: FfiImportCard, song: FfiImportSong) {
        editMatches(song) { it.copy(asked = null) }
        ask(card, song.id, song.reason) { core, heldMs -> core.removeLibrarySong(card.id, song.id, heldMs) }
    }

    private fun ask(
        card: FfiImportCard,
        id: String,
        about: Enum<*>,
        request: suspend (core: CoreClient, heldMs: ULong) -> FfiImportRefusal?,
    ) {
        val core = coreProvider() ?: return
        val heldMs = pressHeldMs()
        updateState { it.withImports { copy(refusals = refusals - id) } }
        scope.launch {
            val refusal = withContext(ioDispatcher) {
                runCatching { request(core, heldMs) }.getOrDefault(FfiImportRefusal.NoAnswer)
            } ?: return@launch
            val reason = text(importRefusalText(refusal))
            if (readState().showTransfersSheet) {
                val refused = LibraryImportRefusal(card.id, about, reason)
                updateState { it.withImports { copy(refusals = refusals + (id to refused)) } }
            } else {
                onRefused(reason)
            }
        }
    }

    private fun AppUiState.withImports(change: LibraryImportsUiState.() -> LibraryImportsUiState) =
        copy(libraryImports = libraryImports.change())
}

/** What a listener is told once [song] needs nothing more. */
@StringRes
internal fun solvedText(song: FfiSolvedSong): Int =
    if (song.isImported) R.string.activity_song_imported else R.string.activity_song_off_the_list

@StringRes
internal fun importRefusalText(refusal: FfiImportRefusal): Int = when (refusal) {
    FfiImportRefusal.NoAnswer -> R.string.errors_server_unreachable
    FfiImportRefusal.AnotherRunning -> R.string.activity_another_running
    FfiImportRefusal.FilesGone -> R.string.activity_reason_files_gone
    FfiImportRefusal.FilesChanged -> R.string.activity_reason_files_changed
    is FfiImportRefusal.Said -> refusalText(refusal.reason)
}
