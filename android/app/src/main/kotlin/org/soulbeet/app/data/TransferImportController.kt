package org.soulbeet.app.data

import androidx.annotation.StringRes
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MatchPickerUiState
import org.soulbeet.app.R
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiTransferRefusal
import org.soulbeet.corebindings.CoreClient

/** Finds the matches of a kept download, and imports it again the way its listener chose. */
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
    private val importing = mutableSetOf<String>()

    fun findMatches(item: String) {
        if (readState().matchPickerState?.let { it.itemKey == item && it.choices == null } == true) return
        val finding = MatchPickerUiState(itemKey = item)
        updateState { it.copy(matchPickerState = finding, transferRefusals = it.transferRefusals - item) }
        scope.launch {
            val answer = ask { it.fetchImportChoices(item) } ?: return@launch
            answer.fold(
                onSuccess = { advance(finding, finding.copy(choices = it)) },
                onFailure = {
                    advance(finding, null)
                    // An import asked for meanwhile says itself how it goes.
                    if (item !in importing) refuse(item, TransferRequest.FIND_MATCHES, it)
                },
            )
        }
    }

    fun close() {
        updateState { it.copy(matchPickerState = null) }
    }

    /** Matches that are open stay for another choice until the server takes this one. */
    fun import(item: String, choice: FfiImportChoice) {
        if (!importing.add(item)) return
        advance(MatchPickerUiState(itemKey = item), null)
        updateState { it.copy(transferRefusals = it.transferRefusals - item) }
        scope.launch {
            val answer = ask { it.resolveImportChoice(item, choice) }
            importing -= item
            answer?.fold(
                onSuccess = { closeMatchesOf(item) },
                onFailure = { refuse(item, TransferRequest.IMPORT, it) },
            )
        }
    }

    private fun refuse(item: String, asked: TransferRequest, error: Throwable) {
        val refusal = TransferRefusal(asked, text(refusalText(error)))
        if (error is FfiException.TransferRefused && error.gone) {
            closeMatchesOf(item)
        } else {
            updateState { it.withRefusal(listOf(item), refusal) }
        }
        if (!readState().says(listOf(item), refusal)) onRefused(refusal.reason)
    }

    private fun closeMatchesOf(item: String) {
        updateState { state ->
            state.copy(matchPickerState = state.matchPickerState?.takeUnless { it.itemKey == item })
        }
    }

    /** A late answer leaves a picker that moved on alone. */
    private fun advance(from: MatchPickerUiState, to: MatchPickerUiState?) {
        updateState { if (it.matchPickerState == from) it.copy(matchPickerState = to) else it }
    }

    /** Null once the listener who asked has signed out. */
    private suspend fun <T> ask(request: suspend (CoreClient) -> T): Result<T>? {
        val core = coreProvider() ?: return Result.failure(FfiException.Offline(""))
        val asked = session()
        val answer = withContext(ioDispatcher) { runCatching { request(core) } }
        return answer.takeIf { session() == asked }
    }
}

/** Why a request about a download failed. The words a server sends with its refusal are English. */
@StringRes
internal fun refusalText(error: Throwable): Int = when (error) {
    is FfiException.TransferRefused -> when (error.reason) {
        FfiTransferRefusal.MOVED_ON -> R.string.downloads_refused_moved_on
        FfiTransferRefusal.FILES_GONE -> R.string.downloads_refused_files_gone
        FfiTransferRefusal.MATCH_UNUSABLE -> R.string.downloads_refused_match
        FfiTransferRefusal.LINK_UNUSABLE -> R.string.downloads_refused_link
        FfiTransferRefusal.INPUT_UNUSABLE -> R.string.downloads_refused_input
        FfiTransferRefusal.SOURCE_GONE -> R.string.downloads_refused_source_gone
        FfiTransferRefusal.OTHER -> R.string.errors_try_again
    }
    is FfiException.ServerHttp ->
        if (error.status.toInt() == 401) R.string.errors_session_expired else R.string.errors_try_again
    is FfiException.Http, is FfiException.Offline -> R.string.errors_server_unreachable
    else -> R.string.errors_try_again
}
