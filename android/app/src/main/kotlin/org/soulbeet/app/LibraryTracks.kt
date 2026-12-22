package org.soulbeet.app

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackPage
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.corebindings.CoreClient

private const val PAGE_SIZE = 100
private const val MAX_PAGE_SIZE = 500
private const val MAX_REREAD = 2000
private const val MAX_QUEUE = 5000
private const val TYPING_PAUSE_MS = 200L

/** What the Tracks list was asked for. */
data class LibraryTracksQuery(
    val text: String,
    val sort: FfiTrackSort,
    val ascending: Boolean,
    val offlineOnly: Boolean,
)

enum class LibraryTracksQueue { PLAY_ALL, SHUFFLE }

/** Which question the shown tracks answer, and what is under way for the next answer. */
data class LibraryTracksStatus(
    val shown: LibraryTracksQuery? = null,
    val updatedAtMs: Long = 0L,
    val loading: Boolean = false,
    val loadingMore: Boolean = false,
    /** The last try for the current question, or for the shown tracks again, got no answer. */
    val failed: Boolean = false,
    /** What failed is on its way again. */
    val retrying: Boolean = false,
    val moreFailed: Boolean = false,
    val preparing: LibraryTracksQueue? = null,
)

val AppUiState.libraryTracksQuery: LibraryTracksQuery
    get() = LibraryTracksQuery(
        text = libraryTrackQuery.trim(),
        sort = libraryTrackSort,
        ascending = libraryTrackSortAsc,
        offlineOnly = config.offlineOnly,
    )

/**
 * The shown tracks answer the words in the filter and the chosen order. Only then may anything act
 * on them as a list.
 */
val AppUiState.libraryTracksSettled: Boolean
    get() = libraryTracksStatus.shown == libraryTracksQuery

/** The tracks shown so far, read again from the start. [run] is null when that failed. */
internal class LibraryTracksReread(
    val generation: Long,
    val query: LibraryTracksQuery,
    val run: LibraryTracksRun?,
)

/** Tracks from the start of a query. */
internal class LibraryTracksRun(val tracks: List<FfiTrack>, val total: Long, val nextOffset: Int)

internal class LibraryTracksController(
    private val scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val coreProvider: () -> CoreClient?,
    private val state: MutableStateFlow<AppUiState>,
    private val play: (tracks: List<FfiTrack>, queue: LibraryTracksQueue, cutShort: Boolean) -> Unit,
    private val now: () -> Long = System::currentTimeMillis,
) {
    private var loadJob: Job? = null
    private var queueJob: Job? = null
    private var pausing = false

    /** Read by a refresh on another thread. */
    @Volatile
    private var generation = 0L

    /** The list came on screen. */
    fun open() {
        val shown = state.value
        if (!shown.libraryTracksSettled && !shown.libraryTracksStatus.loading) load()
    }

    fun type(text: String) = ask(if (text.isBlank()) 0L else TYPING_PAUSE_MS) {
        it.copy(libraryTrackQuery = text)
    }

    fun sortBy(sort: FfiTrackSort) = ask {
        it.copy(
            libraryTrackSort = sort,
            libraryTrackSortAsc = if (it.libraryTrackSort == sort) {
                !it.libraryTrackSortAsc
            } else {
                defaultAscendingForTrackSort(sort)
            },
        )
    }

    fun reverse() = ask { it.copy(libraryTrackSortAsc = !it.libraryTrackSortAsc) }

    /** Search on the keyboard: no more waiting for further letters. */
    fun submit() {
        val status = state.value.libraryTracksStatus
        if (pausing) load() else if (status.failed) retry()
    }

    fun retry() {
        val shown = state.value
        if (shown.libraryTracksStatus.loading) return
        if (!shown.libraryTracksSettled) {
            load()
            update { it.copy(retrying = it.loading) }
            return
        }
        update { it.copy(failed = false) }
        loadJob?.cancel()
        loadJob = scope.launch {
            val core = coreProvider()
            val reread = core?.let { reread(it) } ?: failedReread()
            state.update { apply(it, reread) }
        }
    }

    /** The question changed from outside, as Offline Only does. */
    fun reload() = load()

    fun loadMore() {
        val shown = state.value
        val status = shown.libraryTracksStatus
        if (!shown.libraryTracksSettled || !shown.libraryTracksHasMore || status.loadingMore) return
        loadJob?.cancel()
        generation++
        val query = shown.libraryTracksQuery
        val offset = shown.libraryTracksNextOffset
        update { it.copy(loadingMore = true, moreFailed = false) }
        loadJob = scope.launch {
            val page = answer { it.page(query, offset, PAGE_SIZE) }
            state.update { state ->
                if (page == null) {
                    return@update state.withTracksStatus { it.copy(loadingMore = false, moreFailed = true) }
                }
                val total = page.totalCount.toLong()
                val nextOffset = offset + page.tracks.size
                state.copy(
                    libraryTracks = (state.libraryTracks + page.tracks).distinctBy { it.id },
                    libraryTracksTotal = total,
                    libraryTracksNextOffset = nextOffset,
                    libraryTracksHasMore = page.tracks.isNotEmpty() && nextOffset < total,
                ).withTracksStatus { it.copy(loadingMore = false) }
            }
        }
    }

    fun play(queue: LibraryTracksQueue) {
        val shown = state.value
        if (!shown.libraryTracksSettled || shown.libraryTracks.isEmpty()) return
        dropQueue()
        if (!shown.libraryTracksHasMore) {
            play(shown.libraryTracks, queue, false)
            return
        }
        val query = shown.libraryTracksQuery
        update { it.copy(preparing = queue) }
        queueJob = scope.launch {
            val run = answer { it.run(query, MAX_QUEUE) }
            queueJob = null
            update { it.copy(preparing = null) }
            val current = state.value
            // It was meant for the device that played when it was pressed.
            if (current.controlledDeviceId != shown.controlledDeviceId) return@launch
            play(run?.tracks?.takeIf { it.isNotEmpty() } ?: current.libraryTracks, queue, run == null)
        }
    }

    /** Something else plays, or other tracks are asked for: what was being prepared is void. */
    fun dropQueue() {
        queueJob?.cancel()
        queueJob = null
        update { it.copy(preparing = null) }
    }

    fun reset() {
        loadJob?.cancel()
        generation++
        pausing = false
        dropQueue()
        update { LibraryTracksStatus() }
    }

    /**
     * Reads the tracks shown so far again after the library changed, or the first ones if there are
     * none. Null while another request brings them anyway.
     */
    suspend fun reread(core: CoreClient): LibraryTracksReread? {
        val shown = state.value
        val status = shown.libraryTracksStatus
        val wanted = shown.libraryCategory == LibraryCategory.TRACKS || shown.libraryTracks.isNotEmpty()
        if (!wanted || status.loading || status.loadingMore) return null
        val query = shown.libraryTracksQuery
        val asked = generation
        val count = if (shown.libraryTracksSettled) shown.libraryTracksNextOffset else 0
        val run = attempt { core.run(query, count.coerceIn(PAGE_SIZE, MAX_REREAD)) }
        return LibraryTracksReread(asked, query, run)
    }

    /** Takes [reread] unless a newer request was started or something else was asked for since. */
    fun apply(state: AppUiState, reread: LibraryTracksReread?): AppUiState {
        if (reread == null || reread.generation != generation) return state
        return if (reread.query == state.libraryTracksQuery) state.withRun(reread.query, reread.run) else state
    }

    private fun failedReread() = LibraryTracksReread(generation, state.value.libraryTracksQuery, null)

    private fun ask(pauseMs: Long = 0L, change: (AppUiState) -> AppUiState) {
        val before = state.value.libraryTracksQuery
        state.update(change)
        if (state.value.libraryTracksQuery != before) load(pauseMs)
    }

    private fun load(pauseMs: Long = 0L) {
        loadJob?.cancel()
        dropQueue()
        generation++
        pausing = false
        // Back to the question that is still shown.
        val settled = state.value.libraryTracksSettled
        update {
            it.copy(
                loading = !settled,
                loadingMore = false,
                failed = false,
                retrying = false,
                moreFailed = false,
            )
        }
        if (settled) return
        val query = state.value.libraryTracksQuery
        pausing = pauseMs > 0
        loadJob = scope.launch {
            delay(pauseMs)
            pausing = false
            if (coreProvider() == null) state.update { it.copy(libraryOpenFailed = true) }
            val run = answer { it.run(query, PAGE_SIZE) }
            state.update { it.withRun(query, run) }
        }
    }

    private fun AppUiState.withRun(query: LibraryTracksQuery, run: LibraryTracksRun?): AppUiState {
        if (run == null) return withTracksStatus { it.copy(loading = false, failed = true, retrying = false) }
        return copy(
            libraryTracks = run.tracks,
            libraryTracksTotal = run.total,
            libraryTracksNextOffset = run.nextOffset,
            libraryTracksHasMore = run.tracks.isNotEmpty() && run.nextOffset < run.total,
        ).withTracksStatus {
            LibraryTracksStatus(shown = query, updatedAtMs = now(), preparing = it.preparing)
        }
    }

    private fun AppUiState.withTracksStatus(change: (LibraryTracksStatus) -> LibraryTracksStatus) =
        copy(libraryTracksStatus = change(libraryTracksStatus))

    private fun update(change: (LibraryTracksStatus) -> LibraryTracksStatus) =
        state.update { it.withTracksStatus(change) }

    /** Null when there is no answer. A request that is no longer wanted ends here. */
    private suspend fun <T> answer(ask: suspend (CoreClient) -> T): T? =
        coreProvider()?.let { core -> attempt { ask(core) } }

    private suspend fun <T> attempt(ask: suspend () -> T): T? = withContext(dispatcher()) {
        try {
            ask()
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            null
        }
    }

    private suspend fun CoreClient.page(query: LibraryTracksQuery, offset: Int, limit: Int): FfiTrackPage =
        listTracks(
            query = query.text.takeIf { it.isNotEmpty() },
            sort = query.sort,
            ascending = query.ascending,
            offlineOnly = query.offlineOnly,
            starredOnly = false,
            limit = limit.toUInt(),
            offset = offset.toUInt(),
        )

    /** Up to [count] tracks from the start. */
    private suspend fun CoreClient.run(query: LibraryTracksQuery, count: Int): LibraryTracksRun {
        val tracks = LinkedHashMap<String, FfiTrack>()
        var offset = 0
        var total = 0L
        do {
            val page = page(query, offset, (count - offset).coerceAtMost(MAX_PAGE_SIZE))
            total = page.totalCount.toLong()
            page.tracks.forEach { tracks.putIfAbsent(it.id, it) }
            offset += page.tracks.size
        } while (page.tracks.isNotEmpty() && offset < total && offset < count)
        return LibraryTracksRun(tracks.values.toList(), total, offset)
    }
}
