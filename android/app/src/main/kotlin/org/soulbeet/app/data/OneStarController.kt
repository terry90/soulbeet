package org.soulbeet.app.data

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.R
import org.soulbeet.core.FfiException
import org.soulbeet.corebindings.CoreClient

/** What the app knows about the setting that lets a rating sync delete songs rated one star. */
data class OneStarUi(
    /** The last answer of the server. Null after a failed read. It does not mean off. */
    val enabled: Boolean? = null,
    /** Off, and a change would be heard of. Only then does nothing warn of the deletion. */
    val surelyOff: Boolean = false,
    val loading: Boolean = false,
    val saving: Boolean = false,
    val refused: Refusal? = null,
) {
    /** The last change, which the server did not take. */
    data class Refusal(val asked: Boolean, val why: SettingNotSaved)
}

/** Why a setting was not saved, in the words the website has for the same answer. */
sealed interface SettingNotSaved {
    data object SignedOut : SettingNotSaved
    data object NoAnswer : SettingNotSaved
    data object Other : SettingNotSaved
    data class Status(val code: Int) : SettingNotSaved

    /** The server gave a reason that is meant for the listener. */
    data class Said(val words: String) : SettingNotSaved

    @Composable
    fun message(): String = when (this) {
        SignedOut -> stringResource(R.string.errors_session_expired)
        NoAnswer -> stringResource(R.string.errors_server_unreachable)
        Other -> stringResource(R.string.errors_try_again)
        is Status -> stringResource(R.string.errors_server_status, code)
        is Said -> words
    }

    companion object {
        fun of(problem: Throwable?): SettingNotSaved = when (problem) {
            is FfiException.ServerHttp -> when (val status = problem.status.toInt()) {
                401 -> SignedOut
                500 -> Other
                else -> if (problem.body.isEmpty()) Status(status) else Said(problem.body)
            }
            is FfiException.Http, is FfiException.Offline -> NoAnswer
            else -> Other
        }
    }
}

/** Reads and writes the switch. It shows what the server said last, never what was asked for. */
internal class OneStarController(
    private val scope: CoroutineScope,
    private val read: () -> OneStarUi,
    private val update: ((OneStarUi) -> OneStarUi) -> Unit,
    private val coreProvider: () -> CoreClient?,
    private val dispatcher: () -> CoroutineDispatcher,
) {
    private var account = 0
    private var question = 0
    private var missed = false

    /** Asks the server again. The switch keeps its last answer meanwhile. */
    fun load() {
        val core = coreProvider()
        if (core == null || core.isOfflineOnly()) {
            update { it.copy(enabled = core?.oneStarDeletionRead(), surelyOff = false, loading = false) }
            return
        }
        val finish = beginRead(core) ?: return
        scope.launch {
            attempt { core.refreshOneStarDeletion() }
            finish()
        }
    }

    /** Complete a standalone or shared settings read only if it still belongs to this account. */
    fun beginRead(core: CoreClient): (() -> Unit)? {
        if (read().saving) {
            missed = true
            return null
        }
        val asked = account
        question += 1
        val number = question
        update { it.copy(surelyOff = false, loading = true) }
        return {
            if (asked == account && coreProvider() === core && number == question) {
                update { it.copy(loading = false) }
                adopt()
            }
        }
    }

    /** Shows what the core knows now. The core is the only one that decides about off. */
    fun adopt() {
        val core = coreProvider() ?: return
        if (read().saving) return
        val said = core.oneStarDeletionRead()
        val surelyOff = core.oneStarDeletion() == false
        update { ui -> ui.copy(enabled = said, surelyOff = surelyOff, refused = ui.refused.takeUnless { it?.asked == said }) }
    }

    fun set(on: Boolean) {
        val core = coreProvider() ?: return
        if (core.isOfflineOnly() || read().saving) return
        val asked = account
        update { it.copy(saving = true, refused = null) }
        scope.launch {
            val saved = attempt { core.setOneStarDeletion(on) }
            if (asked != account || coreProvider() !== core) return@launch
            // Where nobody can say what the server has, the switch says so.
            val refused = saved.isFailure && core.oneStarDeletionRead() == !on
            val refusal = OneStarUi.Refusal(on, SettingNotSaved.of(saved.exceptionOrNull())).takeIf { refused }
            update { it.copy(saving = false, refused = refusal) }
            adopt()
            // The server told of a change meanwhile, perhaps of this one.
            if (missed) {
                missed = false
                load()
            }
        }
    }

    /** Another account has a setting of its own. */
    fun forget() {
        account += 1
        missed = false
        update { OneStarUi() }
    }

    private suspend fun <T> attempt(call: suspend () -> T): Result<T> = withContext(dispatcher()) {
        try {
            Result.success(call())
        } catch (stop: CancellationException) {
            throw stop
        } catch (problem: Exception) {
            Result.failure(problem)
        }
    }
}
