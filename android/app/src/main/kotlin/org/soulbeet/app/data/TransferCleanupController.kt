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

    data class Review(val scope: String, val files: List<String>) : DiscardStep

    /** The files are not the ones that were shown, so nothing was deleted. */
    data object Changed : DiscardStep

    data class Deleting(val files: List<String>) : DiscardStep

    /** Matching stopped, with [files] left on disk. */
    data class Left(val deleted: Int, val files: List<String>) : DiscardStep

    data object Gone : DiscardStep

    data object Unsupported : DiscardStep

    data object Unconfirmed : DiscardStep

    data class Refused(val unreachable: Boolean) : DiscardStep

    val canCheckAgain get() = this is Changed || this is Unconfirmed || this is Refused

    /** Nothing can be deleted here any more. */
    val isOver get() = this is Left || this is Gone || this is Unsupported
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
    /** Another one from the moment the listener signs out. */
    private val session: () -> Long,
    private val onDiscarded: (title: String, deleted: Int) -> Unit,
    private val text: (Int) -> String,
    /** Told why, when no row in sight says it. */
    private val onRefused: (reason: String) -> Unit,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) {
    fun stop(items: List<FfiTransferItem>) {
        if (coreProvider() == null) return
        val asked = items.map { it.item } - readState().stoppingTransfers
        if (asked.isEmpty()) return
        updateState {
            it.copy(
                stoppingTransfers = it.stoppingTransfers + asked,
                transferRefusals = it.transferRefusals - asked.toSet(),
            )
        }
        scope.launch {
            val answer = ask { it.stopDownloads(asked) } ?: return@launch
            val refusal = answer.exceptionOrNull()?.let { TransferRefusal(TransferRequest.STOP, text(refusalText(it))) }
            updateState { state ->
                val stopped = state.copy(stoppingTransfers = state.stoppingTransfers - asked.toSet())
                if (refusal == null) stopped else stopped.withRefusal(asked, refusal)
            }
            if (refusal != null && !readState().says(asked, refusal)) onRefused(refusal.reason)
        }
    }

    /** The rows say how it goes. A second request while the first is on its way sends nothing. */
    fun checkLibrary(items: List<String>) {
        if (coreProvider() == null) return
        updateState { it.copy(transferRefusals = it.transferRefusals - items.toSet()) }
        scope.launch {
            val refused = ask { it.checkLibrary(items) }?.exceptionOrNull() ?: return@launch
            val refusal = TransferRefusal(TransferRequest.CHECK_LIBRARY, text(refusalText(refused)))
            updateState { it.withRefusal(items, refusal) }
            if (!readState().says(items, refusal)) onRefused(refusal.reason)
        }
    }

    /** A list that opens anew tells no more how the looks before it ended. */
    fun forgetLooks() {
        val core = coreProvider() ?: return
        scope.launch { withContext(ioDispatcher) { runCatching { core.forgetLooks() } } }
    }

    fun clearHistory(items: List<String>) {
        val core = coreProvider() ?: return
        scope.launch { withContext(ioDispatcher) { runCatching { core.clearTransferHistory(items) } } }
    }

    fun dismiss(items: List<String>) {
        val core = coreProvider() ?: return
        scope.launch { withContext(ioDispatcher) { runCatching { core.dismissTransfers(items) } } }
    }

    fun openReview(item: String, title: String) {
        updateState { it.copy(discardReview = DiscardReviewUiState(item, title)) }
        check(item)
    }

    fun checkAgain() {
        val review = readState().discardReview ?: return
        if (!review.step.canCheckAgain) return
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
            val answer = ask { it.discardDownloads(review.item, shown.scope) }?.toStep() ?: return@launch
            val step = if (answer is DiscardStep.Review) DiscardStep.Changed else answer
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
            val step = ask { it.previewDiscard(item) }?.toStep() ?: return@launch
            readState().discardReview?.takeIf { it.item == item && it.step == DiscardStep.Checking }
                ?.let { advance(it, step) }
        }
    }

    /** A late answer leaves a review that moved on alone. */
    private fun advance(from: DiscardReviewUiState, step: DiscardStep) {
        updateState { if (it.discardReview == from) it.copy(discardReview = from.copy(step = step)) else it }
    }

    /** Null once the listener who asked has signed out. */
    private suspend fun <T> ask(request: suspend (CoreClient) -> T): Result<T>? {
        val core = coreProvider() ?: return Result.failure(IllegalStateException())
        val asked = session()
        val answer = withContext(ioDispatcher) { runCatching { request(core) } }
        return answer.takeIf { session() == asked }
    }

    private fun Result<FfiDiscardReply>.toStep(): DiscardStep = fold(
        onSuccess = { reply ->
            when (reply) {
                is FfiDiscardReply.Review -> DiscardStep.Review(reply.scope, reply.files)
                is FfiDiscardReply.Discarded -> DiscardStep.Left(reply.deleted.toInt(), reply.left)
                FfiDiscardReply.Gone -> DiscardStep.Gone
                FfiDiscardReply.Unsupported -> DiscardStep.Unsupported
                FfiDiscardReply.Unconfirmed -> DiscardStep.Unconfirmed
            }
        },
        onFailure = { DiscardStep.Refused(unreachable = it is FfiException.Http || it is FfiException.Offline) },
    )
}
