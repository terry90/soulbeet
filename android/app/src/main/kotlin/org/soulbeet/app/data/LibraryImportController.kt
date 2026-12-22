package org.soulbeet.app.data

import androidx.annotation.StringRes
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.core.FfiImportCard
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiImportRefusal
import org.soulbeet.core.FfiImportSong
import org.soulbeet.core.FfiLibraryImports
import org.soulbeet.core.FfiOpenKind
import org.soulbeet.corebindings.CoreClient

/** Why the server refused what was asked while the import or the song was [about] this. */
data class LibraryImportRefusal(val about: Enum<*>, val reason: String)

/** The imports of folders into the library, as the sheet shows them. */
data class LibraryImportsUiState(
    /** What still goes on or needs its listener, newest first. */
    val cards: List<FfiImportCard> = emptyList(),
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
) {
    /** What is refused is about the import or the song as it was then. */
    fun refusal(card: FfiImportCard): String? = refusals[card.id]?.takeIf { it.about == card.status }?.reason

    fun refusal(song: FfiImportSong): String? = refusals[song.id]?.takeIf { it.about == song.reason }?.reason
}

internal fun AppUiState.withLibraryImports(imports: FfiLibraryImports?, nowMs: Long): AppUiState {
    if (imports == null || config.offlineOnly) return copy(libraryImports = LibraryImportsUiState())
    val cards = imports.cards.filter { !it.isSettled }
    val shown = cards.flatMap { listOfNotNull(it.id, it.open?.song?.id) }
    return copy(
        libraryImports = LibraryImportsUiState(
            cards = cards,
            openSongs = imports.openSongs.toInt(),
            isHeld = imports.isHeld,
            isOffline = imports.isOffline,
            cameAtMs = nowMs,
            refusals = libraryImports.refusals.filterKeys { it in shown },
            drafts = if (cards.isEmpty()) emptyMap() else libraryImports.drafts,
        ),
    )
}

/** What a listener asks of the library imports. */
interface LibraryImportActions {
    /** Whether the cards are on the screen. Only then their songs are read. */
    fun show(isShown: Boolean)

    fun control(card: FfiImportCard, control: FfiImportControl)

    fun showKind(card: FfiImportCard, kind: FfiOpenKind)

    /** To the song after the one shown, or the one before it. */
    fun turn(card: FfiImportCard, forward: Boolean)

    fun readAgain(card: FfiImportCard)

    /** Puts the matches of a song beside what was chosen and typed for it before. */
    fun findMatches(song: FfiImportSong)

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
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) : LibraryImportActions {
    override fun show(isShown: Boolean) {
        coreProvider()?.showLibraryImports(isShown)
    }

    override fun control(card: FfiImportCard, control: FfiImportControl) =
        ask(card.id, card.status) { it.controlLibraryImport(card.id, control) }

    override fun showKind(card: FfiImportCard, kind: FfiOpenKind) {
        coreProvider()?.showImportKind(card.id, kind)
    }

    override fun turn(card: FfiImportCard, forward: Boolean) {
        coreProvider()?.turnImportSong(card.id, forward)
    }

    override fun readAgain(card: FfiImportCard) {
        coreProvider()?.readImportSongsAgain(card.id)
    }

    override fun findMatches(song: FfiImportSong) = updateState {
        it.withImports {
            val old = drafts[song.id]
            val draft = old?.refill(song.choices) ?: MatchDraft.of(song.choices)
            val isPickGone = old?.picked != null && draft.picked == null
            val gone = LibraryImportRefusal(song.reason, text(R.string.downloads_refused_match))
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
        ask(song.id, song.reason) { it.importLibrarySong(card.id, song.id, choice) }
    }

    override fun remove(card: FfiImportCard, song: FfiImportSong) {
        editMatches(song) { it.copy(asked = null) }
        ask(song.id, song.reason) { it.removeLibrarySong(card.id, song.id) }
    }

    private fun ask(id: String, about: Enum<*>, request: suspend (CoreClient) -> FfiImportRefusal?) {
        val core = coreProvider() ?: return
        updateState { it.withImports { copy(refusals = refusals - id) } }
        scope.launch {
            val refusal = withContext(ioDispatcher) {
                runCatching { request(core) }.getOrDefault(FfiImportRefusal.NoAnswer)
            } ?: return@launch
            val reason = text(importRefusalText(refusal))
            if (readState().showTransfersSheet) {
                updateState { it.withImports { copy(refusals = refusals + (id to LibraryImportRefusal(about, reason))) } }
            } else {
                onRefused(reason)
            }
        }
    }

    private fun AppUiState.withImports(change: LibraryImportsUiState.() -> LibraryImportsUiState) =
        copy(libraryImports = libraryImports.change())
}

@StringRes
internal fun importRefusalText(refusal: FfiImportRefusal): Int = when (refusal) {
    FfiImportRefusal.NoAnswer -> R.string.errors_server_unreachable
    FfiImportRefusal.AnotherRunning -> R.string.activity_another_running
    is FfiImportRefusal.Said -> refusalText(refusal.reason)
}
