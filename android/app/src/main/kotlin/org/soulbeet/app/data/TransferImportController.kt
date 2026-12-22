package org.soulbeet.app.data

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
    private val text: (Int) -> String,
    /** Told why, when the card that asked is out of sight or has nothing kept any more. */
    private val onRefused: (reason: String) -> Unit,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) {
    fun findMatches(item: String) {
        if (readState().matchPickerState?.takeIf { it.itemKey == item }?.isBusy == true) return
        val finding = MatchPickerUiState(itemKey = item, loading = true)
        updateState { it.copy(matchPickerState = finding) }
        scope.launch {
            ask { it.fetchImportChoices(item) }.fold(
                onSuccess = { advance(finding, finding.copy(loading = false, choices = it)) },
                onFailure = { refuse(finding, it) },
            )
        }
    }

    fun close() {
        updateState { if (it.matchPickerState?.submitting == true) it else it.copy(matchPickerState = null) }
    }

    fun import(item: String, choice: FfiImportChoice) {
        val shown = readState().matchPickerState?.takeIf { it.itemKey == item }
        if (shown?.submitting == true) return
        val importing = MatchPickerUiState(itemKey = item, choices = shown?.choices, submitting = true)
        updateState { it.copy(matchPickerState = importing) }
        scope.launch {
            ask { it.resolveImportChoice(item, choice) }.fold(
                onSuccess = { advance(importing, null) },
                onFailure = { refuse(importing, it) },
            )
        }
    }

    private fun refuse(asked: MatchPickerUiState, error: Throwable) {
        val reason = transferRefusal(error, text)
        val isGone = error is FfiException.TransferRefused && error.gone
        val isOutOfSight = asked.submitting && readState().matchPickerState != asked
        if (isGone || isOutOfSight) {
            advance(asked, null)
            onRefused(reason)
        } else {
            advance(asked, asked.copy(loading = false, submitting = false, error = reason))
        }
    }

    /** A late answer leaves a card that moved on alone. */
    private fun advance(from: MatchPickerUiState, to: MatchPickerUiState?) {
        updateState { if (it.matchPickerState == from) it.copy(matchPickerState = to) else it }
    }

    private suspend fun <T> ask(request: suspend (CoreClient) -> T): Result<T> {
        val core = coreProvider() ?: return Result.failure(FfiException.Offline(""))
        return withContext(ioDispatcher) { runCatching { request(core) } }
    }
}

/** Why a request about a download failed. The words a server sends with its refusal are English. */
internal fun transferRefusal(error: Throwable, text: (Int) -> String): String = text(
    when (error) {
        is FfiException.TransferRefused -> when (error.reason) {
            FfiTransferRefusal.MOVED_ON -> R.string.downloads_refused_moved_on
            FfiTransferRefusal.FILES_GONE -> R.string.downloads_refused_files_gone
            FfiTransferRefusal.MATCH_UNUSABLE -> R.string.downloads_refused_match
            FfiTransferRefusal.LINK_UNUSABLE -> R.string.downloads_refused_link
            FfiTransferRefusal.INPUT_UNUSABLE -> R.string.downloads_refused_input
            FfiTransferRefusal.OTHER -> R.string.errors_try_again
        }
        is FfiException.ServerHttp ->
            if (error.status.toInt() == 401) R.string.errors_session_expired else R.string.errors_try_again
        is FfiException.Http, is FfiException.Offline -> R.string.errors_server_unreachable
        else -> R.string.errors_try_again
    },
)
