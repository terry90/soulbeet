package org.soulbeet.app

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.corebindings.CoreClient

/** What Direct search is set to. Its words are those of Search. */
data class DirectSearchUi(
    val isOpen: Boolean = false,
    val scope: FfiDirectScope = FfiDirectScope.FOLDERS,
    /** The services it can ask. Null until the server said. */
    val services: List<FfiDirectService>? = null,
    /** The services are known, or nobody could say. Before that nothing stands below them. */
    val isSettled: Boolean = false,
    /** Those the listener does not want to ask. */
    val unticked: Set<String> = emptySet(),
    /** It should search with every service unticked. */
    val hasNoneTicked: Boolean = false,
) {
    fun isTicked(service: FfiDirectService) = service.id !in unticked
}

/** Asks the services for files by a text, without the catalog. */
class DirectSearch internal constructor(
    private val scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val core: () -> CoreClient?,
    /** Whether the page is in front once it is open. */
    private val isInFront: () -> Boolean,
    notices: PickNotices,
) {
    private val state = MutableStateFlow(DirectSearchUi())
    val ui: StateFlow<DirectSearchUi> = state.asStateFlow()

    /** What was found stays after a download. */
    val picks = SourcePicks(
        scope = scope,
        stays = true,
        isInSight = { state.value.isOpen && isInFront() },
        notices = notices,
        onQueued = { _, _ -> },
    )

    private var asking: Job? = null
    private var searches = 0

    /** Opens the page without searching. What it found for other words is gone. */
    fun open() {
        picks.hide()
        state.update { it.copy(isOpen = true, hasNoneTicked = false) }
        lookForServices()
    }

    /** Asks which services there are. They change while the app is open. */
    internal fun lookForServices() {
        if (asking?.isActive == true) return
        state.update { it.copy(isSettled = it.services != null) }
        asking = scope.launch {
            val on = try {
                withContext(dispatcher()) { core()?.directSearchServices() }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // The search asks for them by itself.
                null
            }
            state.update { it.copy(services = on ?: it.services, isSettled = true) }
        }
    }

    internal fun cameIntoSight() {
        picks.cameIntoSight()
        lookForServices()
    }

    internal fun wentOutOfSight() = picks.wentOutOfSight()

    fun leave() = state.update { it.copy(isOpen = false) }

    fun setScope(scope: FfiDirectScope) = state.update { it.copy(scope = scope) }

    fun toggle(service: String) = state.update {
        it.copy(
            unticked = if (service in it.unticked) it.unticked - service else it.unticked + service,
            hasNoneTicked = false,
        )
    }

    internal fun typed() = state.update { it.copy(hasNoneTicked = false) }

    /** Looks for [words], unless it does so already, or takes the results away when there are none. */
    fun search(words: String) {
        if (words.isBlank()) {
            typed()
            return picks.hide()
        }
        val now = state.value
        if (now.services == null) lookForServices()
        val services = now.services.orEmpty()
        val ticked = services.filter(now::isTicked)
        val hasNoneTicked = ticked.isEmpty() && services.isNotEmpty()
        state.update { it.copy(hasNoneTicked = hasNoneTicked) }
        val core = core()
        if (hasNoneTicked || core == null) return
        val target = FfiPickTarget.Words(words.trim(), now.scope, ticked.map { it.id })
        val running = picks.shown.value?.takeIf { it.view.searching }
        if (running?.of?.target == target) return
        searches += 1
        picks.open(core, SourcePickFor("direct $searches", target))
    }

    /** Another server has other services, and Offline Only none. */
    internal fun clear() {
        asking?.cancel()
        picks.clear()
        state.update { DirectSearchUi(scope = it.scope, unticked = it.unticked) }
    }
}
