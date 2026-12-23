package org.soulbeet.app.data

import androidx.annotation.StringRes
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiTransferRefusal
import org.soulbeet.corebindings.CoreClient

/**
 * Finds the matches of a kept download, keeps what its listener chose and typed, and imports it the
 * way they said.
 */
class TransferImportController(
    private val scope: CoroutineScope,
    private val readState: () -> AppUiState,
    private val updateState: ((AppUiState) -> AppUiState) -> Unit,
    private val coreProvider: () -> CoreClient?,
    /** Another one from the moment the listener signs out. */
    private val session: () -> Long,
    private val text: (Int) -> String,
    /** Told why, when no card in sight says it. */
    private val onRefused: (reason: String) -> Unit,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) {
    private val finding = mutableMapOf<String, Job>()
    private val importing = mutableSetOf<String>()

    /** Matches that were found before stay as they are until there is an answer. */
    fun findMatches(item: String) {
        if (finding[item]?.isActive == true || item in importing) return
        updateState { state ->
            val picker = state.matchPickers[item] ?: MatchPickerUiState()
            state.copy(
                matchPickers = state.matchPickers + (item to picker.copy(isFinding = true)),
                transferRefusals = if (picker.isOpen) state.transferRefusals else state.transferRefusals - item,
            )
        }
        load(item)
    }

    private fun load(item: String) {
        finding[item] = scope.launch {
            ask { it.fetchImportChoices(item) }?.fold(
                onSuccess = { show(item, it) },
                onFailure = { refuseMatches(item, it) },
            )
        }
    }

    /** The server words a match in the language of the app, so the ones in front of the listener load again. */
    fun languageChanged() {
        readState().matchPickers.filterValues { it.isOpen || it.isFinding }.keys.forEach { item ->
            finding.remove(item)?.cancel()
            findMatches(item)
        }
    }

    private fun show(item: String, found: FfiMatchChoices) = updateState { state ->
        val old = state.matchPickers[item]?.draft
        val draft = old?.refill(found) ?: MatchDraft.of(found)
        val isPickGone = old?.picked != null && draft.picked == null && draft.asked == ImportWay.MATCH
        val gone = TransferRefusal(TransferRequest.IMPORT, text(R.string.downloads_refused_match))
        state.copy(
            matchPickers = state.matchPickers + (item to MatchPickerUiState(draft, isOpen = true)),
            transferRefusals = if (isPickGone) state.transferRefusals + (item to gone) else state.transferRefusals,
        )
    }

    private fun refuseMatches(item: String, error: Throwable) {
        val draft = readState().matchPickers[item]?.draft
        if (draft == null || error.isGone) {
            updateState { it.copy(matchPickers = it.matchPickers - item) }
            refuse(item, TransferRequest.FIND_MATCHES, error)
        } else {
            val reason = text(refusalText(error))
            change(item) { MatchPickerUiState(draft, isOpen = true, reloadRefusal = reason) }
        }
    }

    /** Something else was chosen or typed, so the last answer is not about it. */
    fun edit(item: String, change: (MatchDraft) -> MatchDraft) {
        if (item in importing) return
        val old = readState().matchPickers[item]?.draft ?: return
        val new = change(old)
        change(item) { it.copy(draft = new) }
        if (!new.importsTheSameAs(old)) {
            updateState { state ->
                val isAboutImport = state.transferRefusals[item]?.asked == TransferRequest.IMPORT
                if (isAboutImport) state.copy(transferRefusals = state.transferRefusals - item) else state
            }
        }
    }

    /** Hides the matches. What was chosen stays. */
    fun close(item: String) {
        finding.remove(item)?.cancel()
        change(item) { it.copy(isOpen = false, isFinding = false) }
    }

    /** The list is left, so no matches open in it any more. */
    fun closeAll() = readState().matchPickers.keys.forEach(::close)

    /** Its matches stay as they are until its card moves on. */
    fun import(item: String, choice: FfiImportChoice) {
        if (!importing.add(item)) return
        finding.remove(item)?.cancel()
        updateState { it.copy(transferRefusals = it.transferRefusals - item) }
        val way = ImportWay.of(choice)
        change(item) { it.copy(isFinding = false, draft = it.draft?.copy(asked = way)) }
        // The row itself asks about whatever is kept, without its matches.
        val job = readState().matchPickers[item]?.draft?.found?.job.takeIf { way != null }
        scope.launch {
            val answer = try {
                ask { it.resolveImportChoice(item, choice, job) }
            } finally {
                importing -= item
            }
            answer?.fold(
                // Looking again without a choice takes none away.
                onSuccess = { change(item) { it.copy(draft = it.draft?.copy(isSent = way != null)) } },
                onFailure = {
                    refuse(item, TransferRequest.IMPORT, it)
                    if (it.isForAnother) chooseAgain(item)
                },
            )
        }
    }

    /** The matches were those of another import. The ones of what is kept now open under the reason. */
    private fun chooseAgain(item: String) {
        val isSeen = readState().showTransfersSheet
        updateState { state ->
            val pickers = state.matchPickers - item
            val finding = item to MatchPickerUiState(isFinding = true)
            state.copy(matchPickers = if (isSeen) pickers + finding else pickers)
        }
        if (isSeen) load(item)
    }

    private fun refuse(item: String, asked: TransferRequest, error: Throwable) {
        val refusal = TransferRefusal(asked, text(refusalText(error)))
        if (error.isGone) {
            updateState { it.copy(matchPickers = it.matchPickers - item) }
        } else {
            updateState { it.withRefusal(listOf(item), refusal) }
        }
        if (!readState().says(listOf(item), refusal)) onRefused(refusal.reason)
    }

    private fun change(item: String, to: (MatchPickerUiState) -> MatchPickerUiState) = updateState { state ->
        val picker = state.matchPickers[item] ?: return@updateState state
        state.copy(matchPickers = state.matchPickers + (item to to(picker)))
    }

    /** Null once the listener who asked has signed out. */
    private suspend fun <T> ask(request: suspend (CoreClient) -> T): Result<T>? {
        val core = coreProvider() ?: return Result.failure(FfiException.Offline(""))
        val asked = session()
        val answer = withContext(ioDispatcher) { runCatching { request(core) } }
        return answer.takeIf { session() == asked }
    }
}

/** Whether the server keeps nothing of the download any more. */
private val Throwable.isGone get() = this is FfiException.TransferRefused && gone

/** Whether another import is kept by now than the one the choice was made for. */
private val Throwable.isForAnother
    get() = this is FfiException.TransferRefused && reason == FfiTransferRefusal.CHANGED

/** Why a request about a download failed. The words a server sends with its refusal are English. */
@StringRes
internal fun refusalText(error: Throwable): Int = when (error) {
    is FfiException.TransferRefused -> refusalText(error.reason)
    is FfiException.ServerHttp ->
        if (error.status.toInt() == 401) R.string.errors_session_expired else R.string.errors_try_again
    is FfiException.Http, is FfiException.Offline -> R.string.errors_server_unreachable
    else -> R.string.errors_try_again
}

@StringRes
internal fun refusalText(reason: FfiTransferRefusal): Int = when (reason) {
    FfiTransferRefusal.MOVED_ON -> R.string.downloads_refused_moved_on
    FfiTransferRefusal.CHANGED -> R.string.downloads_refused_changed
    FfiTransferRefusal.FILES_GONE -> R.string.downloads_refused_files_gone
    FfiTransferRefusal.MATCH_UNUSABLE -> R.string.downloads_refused_match
    FfiTransferRefusal.LINK_UNUSABLE -> R.string.downloads_refused_link
    FfiTransferRefusal.INPUT_UNUSABLE -> R.string.downloads_refused_input
    FfiTransferRefusal.SOURCE_GONE -> R.string.downloads_refused_source_gone
    FfiTransferRefusal.OTHER -> R.string.errors_try_again
}
