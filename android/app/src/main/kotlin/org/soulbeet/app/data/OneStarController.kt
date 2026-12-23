package org.soulbeet.app.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.corebindings.CoreClient

/** What the app knows about the setting that lets a rating sync delete songs rated one star. */
data class OneStarUi(
    /** The last answer of the server. Null after a failed read. It does not mean off. */
    val enabled: Boolean? = null,
    /** Off, and a change would be heard of. Only then does nothing warn of the deletion. */
    val surelyOff: Boolean = false,
    val loading: Boolean = false,
    val saving: Boolean = false,
    /** What was asked for when the last change was not saved. */
    val refused: Boolean? = null,
)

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
        if (read().saving) {
            missed = true
            return
        }
        val asked = account
        question += 1
        val number = question
        update { it.copy(surelyOff = false, loading = true) }
        scope.launch {
            attempt { core.refreshOneStarDeletion() }
            if (asked != account || coreProvider() !== core || number != question) return@launch
            update { it.copy(loading = false) }
            adopt()
        }
    }

    /** Shows what the core knows now. The core is the only one that decides about off. */
    fun adopt() {
        val core = coreProvider() ?: return
        if (read().saving) return
        val said = core.oneStarDeletionRead()
        val surelyOff = core.oneStarDeletion() == false
        update { ui -> ui.copy(enabled = said, surelyOff = surelyOff, refused = ui.refused.takeUnless { it == said }) }
    }

    fun set(on: Boolean) {
        val core = coreProvider() ?: return
        if (core.isOfflineOnly() || read().saving) return
        val asked = account
        update { it.copy(saving = true, refused = null) }
        scope.launch {
            val has = attempt { core.setOneStarDeletion(on) }.getOrNull()
            if (asked != account || coreProvider() !== core) return@launch
            // Where nobody can say what the server has, the switch says so.
            update { it.copy(saving = false, refused = on.takeIf { _ -> has == !on }) }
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
