package org.soulbeet.app.data

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.corebindings.CoreClient

/** What the app knows about the setting that lets a rating sync delete songs rated one star. */
data class OneStarUi(
    /** Null while nobody could ask. It does not mean off. */
    val enabled: Boolean? = null,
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

    fun load() {
        val core = coreProvider()
        if (core == null || core.isOfflineOnly()) {
            update { it.copy(enabled = null, loading = false) }
            return
        }
        if (read().saving) return
        val asked = account
        update { it.copy(loading = true) }
        scope.launch {
            val answered = attempt { core.refreshOneStarDeletion() }
            if (asked != account || coreProvider() !== core) return@launch
            update { ui ->
                if (ui.saving) {
                    ui.copy(loading = false)
                } else {
                    val known = core.oneStarDeletion()
                    ui.copy(
                        enabled = known,
                        loading = false,
                        refused = ui.refused.takeUnless { answered.isSuccess && it == known },
                    )
                }
            }
        }
    }

    fun set(on: Boolean) {
        val core = coreProvider() ?: return
        if (core.isOfflineOnly() || read().saving) return
        val asked = account
        update { it.copy(saving = true, refused = null) }
        scope.launch {
            val saved = attempt { core.setOneStarDeletion(on) }
            if (saved.isFailure) attempt { core.refreshOneStarDeletion() }
            if (asked != account || coreProvider() !== core) return@launch
            update {
                it.copy(
                    enabled = core.oneStarDeletion(),
                    saving = false,
                    refused = on.takeIf { saved.isFailure },
                )
            }
        }
    }

    /** Another account has a setting of its own. */
    fun forget() {
        account += 1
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
