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

/** What the Sources view of Search is set to. */
data class DirectSearchUi(
    val isOpen: Boolean = false,
    /** What is in its field. Music keeps its own words. */
    val words: String = "",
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
    /** The server said that none is switched on. */
    val hasNoServices: Boolean get() = services?.isEmpty() == true

    fun isTicked(service: FfiDirectService) = service.id !in unticked
}

/** Asks the services for files by a text, without the catalog. */
class DirectSearch internal constructor(
    private val scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val core: () -> CoreClient?,
    /** Whether the page is in front once it is open. */
    private val isInFront: () -> Boolean,
    /** Offline Only asks nobody. */
    private val canAsk: () -> Boolean,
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

    /** Opens the page without searching. What it found for something else is gone. */
    fun open(words: String, scope: FfiDirectScope?) {
        state.update { it.copy(isOpen = true, words = words, scope = scope ?: it.scope, hasNoneTicked = false) }
        val found = picks.shown.value?.of?.target as? FfiPickTarget.Words
        if (found?.text != words.trim() || found.scope != state.value.scope) picks.hide()
        lookForServices()
    }

    /** Asks which services there are. They change while the app is open. */
    internal fun lookForServices() {
        if (!canAsk() || asking?.isActive == true) return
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

    /** Without words the results are gone too. */
    fun type(words: String) {
        state.update { it.copy(words = words, hasNoneTicked = false) }
        if (words.isBlank()) picks.hide()
    }

    /** Looks for the words, unless it does so already. */
    fun search() {
        val now = state.value
        val words = now.words.trim()
        if (words.isEmpty() || !canAsk() || now.hasNoServices) return
        if (now.services == null) lookForServices()
        val services = now.services.orEmpty()
        val ticked = services.filter(now::isTicked)
        val hasNoneTicked = ticked.isEmpty() && services.isNotEmpty()
        state.update { it.copy(hasNoneTicked = hasNoneTicked) }
        val core = core()
        if (hasNoneTicked || core == null) return
        val target = FfiPickTarget.Words(words, now.scope, ticked.map { it.id })
        val running = picks.shown.value?.takeIf { it.view.searching }
        if (running?.of?.target == target) return
        searches += 1
        picks.open(core, SourcePickFor("direct $searches", target))
    }

    /** Offline Only leaves the page open without its services. */
    internal fun goOffline() {
        asking?.cancel()
        picks.clear()
        state.update { it.copy(services = null, isSettled = false, hasNoneTicked = false) }
    }

    /** Another account starts in Music. */
    internal fun clear() {
        goOffline()
        state.update { DirectSearchUi(scope = it.scope, unticked = it.unticked) }
    }
}
