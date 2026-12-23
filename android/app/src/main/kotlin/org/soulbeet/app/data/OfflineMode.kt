package org.soulbeet.app.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.AlbumDownloadState
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DeviceMove
import org.soulbeet.app.TrackAcquireState

/** What the pages show of the mode. [GOING_ONLINE] until the server has answered or could not. */
enum class OfflineShown { ONLINE, ON, GOING_ONLINE }

/** What is happening to Offline only. The saved setting stays the truth until [Step.CONNECTING]. */
data class OfflineChange(val on: Boolean, val step: Step) {
    enum class Step { SAVING, CONNECTING, FAILED }

    val saving: Boolean get() = step == Step.SAVING

    /** From the press on Go online until the server has answered or could not. */
    val goingOnline: Boolean get() = !on && step != Step.FAILED
}

/** What ends on this phone when the mode goes on. The listener agrees to it first. */
data class OfflineQuestion(
    /** The device that is controlled from here, or that the music is moving to or from. */
    val device: String?,
    /** The server has taken a request and carries on without this phone. */
    val requested: Boolean,
    /** A request is on its way and the server has not answered yet. */
    val unanswered: Boolean,
    /** Copies for this phone that are still loading. Never a question of their own. */
    val copying: Boolean,
    val inPlace: Boolean,
) {
    companion object {
        fun of(state: AppUiState, moving: DeviceMove?, inPlace: Boolean): OfflineQuestion? {
            val songs = state.trackAcquireStates.values.filterIsInstance<TrackAcquireState.InFlight>()
                .map { it.requestId != null || it.jobId != null || it.batchId != null }
            val albums = state.albumDownloadStates.values.filterIsInstance<AlbumDownloadState.InFlight>()
                .map { it.batchId != null || it.trackedTransferKeys.isNotEmpty() }
            val taken = songs + albums
            val device = state.controlledDevice?.name ?: moving?.let { (it.to ?: it.from)?.name }
            return OfflineQuestion(
                device = device,
                requested = taken.any { it } || state.sharedBatch.indexingPollActive ||
                    state.transferSnapshot?.groups.orEmpty().any { it.activeCount > 0u },
                unanswered = taken.any { !it },
                copying = state.pinningTargets.isNotEmpty(),
                inPlace = inPlace,
            ).takeIf { it.device != null || it.requested || it.unanswered }
        }
    }
}

/** Offline only, with the one setter for it. Only the listener's wish changes it, never a connection. */
class OfflineMode(
    private val scope: CoroutineScope,
    private val readState: () -> AppUiState,
    private val updateState: ((AppUiState) -> AppUiState) -> Unit,
    private val moving: () -> DeviceMove?,
    private val save: suspend (Boolean) -> Unit,
    /** The setting is saved: everything in the app follows it. */
    private val applied: suspend (Boolean) -> Unit,
    /** Asks the server. Null when that says nothing about the connection. */
    private val reach: suspend () -> Boolean?,
    private val onAnswer: (Boolean) -> Unit,
    private val onSaveFailed: () -> Unit,
) {
    private var job: Job? = null
    private var latest = 0

    /**
     * The same wish once more changes nothing, so a second press never turns it around.
     *
     * @param inPlace the caller shows itself that saving failed.
     * @param agreed the listener has read the [OfflineQuestion].
     */
    fun set(on: Boolean, inPlace: Boolean = false, agreed: Boolean = false): Job {
        val state = readState()
        val change = state.offlineChange?.takeIf { it.step != OfflineChange.Step.FAILED }
        val running = job?.takeIf { it.isActive }
        if (on == (change?.on ?: state.config.offlineOnly)) {
            if (change == null) forgetFailure()
            closeQuestion()
            return running ?: Job().apply { complete() }
        }
        val question = if (on && !agreed) OfflineQuestion.of(state, moving(), inPlace) else null
        updateState { it.copy(offlineQuestion = question) }
        if (question != null) return Job().apply { complete() }

        val wish = ++latest
        updateState { it.copy(offlineChange = OfflineChange(on, OfflineChange.Step.SAVING)) }
        running?.cancel()
        return scope.launch {
            running?.join()
            val saved = try {
                // A write that has begun is never left halfway.
                withContext(NonCancellable) { save(on) }
                true
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                false
            }
            if (!saved) {
                show(wish, OfflineChange(on, OfflineChange.Step.FAILED).takeIf { inPlace })
                if (!inPlace) onSaveFailed()
                return@launch
            }
            if (!on) show(wish, OfflineChange(false, OfflineChange.Step.CONNECTING))
            applied(on)
            val answered = if (on) null else reach()
            show(wish, null)
            answered?.let(onAnswer)
        }.also { job = it }
    }

    /** An older wish has nothing to say any more. */
    private fun show(wish: Int, change: OfflineChange?) {
        if (wish == latest) updateState { it.copy(offlineChange = change) }
    }

    /** The listener has read what ends and wants the mode. */
    fun agree(): Job? = readState().offlineQuestion?.let { set(true, inPlace = it.inPlace, agreed = true) }

    fun closeQuestion() {
        if (readState().offlineQuestion != null) updateState { it.copy(offlineQuestion = null) }
    }

    fun forgetFailure() {
        if (readState().offlineChange?.step == OfflineChange.Step.FAILED) {
            updateState { it.copy(offlineChange = null) }
        }
    }

    /** Another account uses the app from now on. */
    fun reset() {
        job?.cancel()
        latest++
        updateState { it.copy(offlineChange = null, offlineQuestion = null) }
    }
}
