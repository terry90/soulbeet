package org.soulbeet.app

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.core.FfiNavidromeLink
import org.soulbeet.corebindings.CoreClient

/** What is known about the songs of the library. */
internal enum class LibrarySongs {
    /** Asked in a moment. */
    UNASKED,
    READING,
    UNREAD,
    OFFLINE_ONLY,
    NONE,
    SOME,
}

/** Without Navidrome there are no songs to read. */
private val AppUiState.navidromeMissing: Boolean
    get() = when (libraryStats?.navidrome) {
        FfiNavidromeLink.NOT_LINKED, FfiNavidromeLink.NOT_SET_UP -> true
        FfiNavidromeLink.LINKED, null -> false
    }

/** Only a library that was read whole and has no song is empty. Until a read failed it is on its way. */
internal val AppUiState.librarySongs: LibrarySongs
    get() {
        val stats = libraryStats
        val asking = isSyncing || isCompletingInitialSync
        return when {
            stats != null && stats.trackCount > 0uL -> LibrarySongs.SOME
            !hasLoadedLibrarySnapshot -> if (asking) LibrarySongs.READING else LibrarySongs.UNASKED
            config.offlineOnly -> LibrarySongs.OFFLINE_ONLY
            stats != null && (stats.readWhole || navidromeMissing) -> LibrarySongs.NONE
            asking || (stats != null && !librarySyncFailed) -> LibrarySongs.READING
            else -> LibrarySongs.UNREAD
        }
    }

/** The page of Settings on the website that mends what stands in the way. */
enum class FirstSongsSettings(val tab: String) { ACCOUNT("account"), LIBRARY("library") }

/** The guide on Home while the library has no songs. The preview itself belongs to the share sheet. */
internal class FirstSongsController(
    private val scope: CoroutineScope,
    private val dispatcher: () -> CoroutineDispatcher,
    private val coreProvider: () -> CoreClient?,
    private val api: () -> SoulbeetApiClient,
    private val state: MutableStateFlow<AppUiState>,
    private val sharing: ShareCaptureController,
    private val sync: () -> Unit,
) {
    private var checking: Job? = null

    fun changeLink(link: String) = state.update { it.copy(firstSongsLink = link) }

    fun stands(guide: Boolean) = state.update { it.copy(firstSongsStood = guide) }

    fun preview() {
        if (sharing.state.value.isOpen) return
        val asked = state.value
        scope.launch { sharing.handleIncomingSharedText(asked.firstSongsLink, asked.config, isImport = true) }
    }

    /** The songs of [link] were asked for, so it need not wait in the guide any more. */
    fun imported(link: String) = state.update {
        if (it.firstSongsLink.trim() == link.trim()) it.copy(firstSongsLink = "") else it
    }

    /** What stands in the way may have been mended on the website meanwhile. */
    fun check() {
        val config = state.value.config
        if (checking?.isActive == true || !config.isConfigured || config.offlineOnly) return
        checking = scope.launch {
            if (state.value.navidromeMissing && linkedMeanwhile(config)) sync()
            val folder = api().hasLibraryFolder(config).getOrNull() ?: return@launch
            state.update { if (it.isOf(config)) it.copy(hasMusicFolder = folder) else it }
        }
    }

    private suspend fun linkedMeanwhile(config: PersistedAppConfig): Boolean {
        val core = coreProvider() ?: return false
        val stats = withContext(dispatcher()) {
            runCatching {
                core.fetchBootstrap()
                core.libraryStats()
            }.getOrNull()
        } ?: return false
        state.update { if (it.isOf(config)) it.copy(libraryStats = stats) else it }
        return state.value.isOf(config) && !state.value.navidromeMissing
    }

    fun websiteAddress(page: FirstSongsSettings): String =
        SoulbeetApiClient.normalizeBaseUrl(state.value.config.serverUrl) + "/settings?tab=${page.tab}"

    private fun AppUiState.isOf(config: PersistedAppConfig) = this.config.authToken == config.authToken
}
