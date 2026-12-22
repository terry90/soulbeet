package org.soulbeet.app.data

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.AppUiState
import org.soulbeet.core.FfiDiscardReply
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.corebindings.CoreClient

/** A kept download under review. Nothing of it is deleted before its listener confirms. */
data class DiscardReviewUiState(
    val item: String,
    val title: String,
    val step: DiscardStep = DiscardStep.Checking,
)

sealed interface DiscardStep {
    data object Checking : DiscardStep

    /** [changed] when the server refused the files shown before. */
    data class Review(val scope: String, val files: List<String>, val changed: Boolean = false) : DiscardStep

    data class Deleting(val files: List<String>) : DiscardStep

    /** Matching stopped, with [files] left on disk. */
    data class Left(val deleted: Int, val files: List<String>) : DiscardStep

    data object Gone : DiscardStep

    data object Unsupported : DiscardStep

    data object Unconfirmed : DiscardStep

    data class Refused(val unreachable: Boolean) : DiscardStep
}

/**
 * Stops downloads, looks for songs in the library again, takes finished transfers off the list,
 * and separately reviews and discards kept downloads.
 */
class TransferCleanupController(
    private val scope: CoroutineScope,
    private val readState: () -> AppUiState,
    private val updateState: ((AppUiState) -> AppUiState) -> Unit,
    private val coreProvider: () -> CoreClient?,
    private val onDiscarded: (title: String, deleted: Int) -> Unit,
    private val text: (Int) -> String,
    /** Told why, when the row that asked is out of sight. */
    private val onRefused: (reason: String) -> Unit,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) {
    fun stop(items: List<FfiTransferItem>) {
        val core = coreProvider() ?: return
        val asked = items.map { it.item } - readState().stoppingTransfers
        if (asked.isEmpty()) return
        updateState {
            it.copy(
                stoppingTransfers = it.stoppingTransfers + asked,
                transferRefusals = it.transferRefusals - asked.toSet(),
            )
        }
        scope.launch {
            val refused = withContext(ioDispatcher) { runCatching { core.stopDownloads(asked) }.exceptionOrNull() }
            val refusal = refused?.let { TransferRefusal(TransferRequest.STOP, transferRefusal(it, text)) }
            updateState { state ->
                state.copy(
                    stoppingTransfers = state.stoppingTransfers - asked.toSet(),
                    transferRefusals = refusal?.let { state.transferRefusals + asked.associateWith { _ -> it } }
                        ?: state.transferRefusals,
                )
            }
            if (refusal != null && !readState().showTransfersSheet) onRefused(refusal.reason)
        }
    }

    /** The rows say how it goes. A second request while the first is on its way sends nothing. */
    fun checkLibrary(items: List<String>) {
        val core = coreProvider() ?: return
        updateState { it.copy(transferRefusals = it.transferRefusals - items.toSet()) }
        scope.launch {
            val refused = withContext(ioDispatcher) { runCatching { core.checkLibrary(items) }.exceptionOrNull() }
                ?: return@launch
            val refusal = TransferRefusal(TransferRequest.CHECK_LIBRARY, transferRefusal(refused, text))
            updateState { it.copy(transferRefusals = it.transferRefusals + items.associateWith { refusal }) }
            if (!readState().showTransfersSheet) onRefused(refusal.reason)
        }
    }

    /** A list that opens anew tells no more how the looks before it ended. */
    fun forgetLooks() {
        val core = coreProvider() ?: return
        scope.launch { withContext(ioDispatcher) { runCatching { core.forgetLooks() } } }
    }

    fun clearHistory(items: List<String>) {
        val core = coreProvider() ?: return
        scope.launch { withContext(ioDispatcher) { core.clearTransferHistory(items) } }
    }

    fun dismiss(items: List<String>) {
        val core = coreProvider() ?: return
        scope.launch { withContext(ioDispatcher) { core.dismissTransfers(items) } }
    }

    fun openReview(item: String, title: String) {
        updateState { it.copy(discardReview = DiscardReviewUiState(item, title)) }
        check(item)
    }

    fun checkAgain() {
        val review = readState().discardReview ?: return
        if (review.step !is DiscardStep.Unconfirmed && review.step !is DiscardStep.Refused) return
        advance(review, DiscardStep.Checking)
        check(review.item)
    }

    fun closeReview() {
        updateState { state ->
            if (state.discardReview?.step is DiscardStep.Deleting) state else state.copy(discardReview = null)
        }
    }

    fun confirm() {
        val review = readState().discardReview ?: return
        val shown = review.step as? DiscardStep.Review ?: return
        val deleting = review.copy(step = DiscardStep.Deleting(shown.files))
        advance(review, deleting.step)
        scope.launch {
            val step = ask { it.discardDownloads(review.item, shown.scope) }.toStep(changed = true)
            if (step is DiscardStep.Left && step.files.isEmpty()) {
                updateState { if (it.discardReview == deleting) it.copy(discardReview = null) else it }
                onDiscarded(review.title, step.deleted)
            } else {
                advance(deleting, step)
            }
        }
    }

    private fun check(item: String) {
        scope.launch {
            val step = ask { it.previewDiscard(item) }.toStep(changed = false)
            readState().discardReview?.takeIf { it.item == item && it.step == DiscardStep.Checking }
                ?.let { advance(it, step) }
        }
    }

    /** A late answer leaves a review that moved on alone. */
    private fun advance(from: DiscardReviewUiState, step: DiscardStep) {
        updateState { if (it.discardReview == from) it.copy(discardReview = from.copy(step = step)) else it }
    }

    private suspend fun ask(request: suspend (CoreClient) -> FfiDiscardReply): Result<FfiDiscardReply> {
        val core = coreProvider() ?: return Result.failure(IllegalStateException())
        return withContext(ioDispatcher) { runCatching { request(core) } }
    }

    private fun Result<FfiDiscardReply>.toStep(changed: Boolean): DiscardStep = fold(
        onSuccess = { reply ->
            when (reply) {
                is FfiDiscardReply.Review -> DiscardStep.Review(reply.scope, reply.files, changed)
                is FfiDiscardReply.Discarded -> DiscardStep.Left(reply.deleted.toInt(), reply.left)
                FfiDiscardReply.Gone -> DiscardStep.Gone
                FfiDiscardReply.Unsupported -> DiscardStep.Unsupported
                FfiDiscardReply.Unconfirmed -> DiscardStep.Unconfirmed
            }
        },
        onFailure = { DiscardStep.Refused(unreachable = it is FfiException.Http || it is FfiException.Offline) },
    )
}
