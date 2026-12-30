package org.soulbeet.app

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.soulbeet.core.FfiAcquireChoiceCandidate
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickFound
import org.soulbeet.core.FfiPickQueued
import org.soulbeet.core.FfiPickResult
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.SourcePickHandle
import org.soulbeet.core.SourcePickHandleInterface
import org.soulbeet.core.SourcePickListener
import org.soulbeet.corebindings.CoreClient

/** The album or song a Download options page is for. */
data class SourcePickFor(
    /** Its key among the states of what is acquired. */
    val key: String,
    val target: FfiPickTarget,
    /** Why the app did not choose a source on its own. */
    val reason: FfiManualReason? = null,
    /** The search it found [earlier] with. */
    val searchId: String = "",
    val earlier: List<FfiAcquireChoiceCandidate> = emptyList(),
)

data class SourcePickUi(
    val of: SourcePickFor,
    val view: FfiPickView,
    val pick: SourcePickHandleInterface,
)

/** What became of a download, once its page is out of sight. */
sealed interface PickNotice {
    data class Queued(val songs: FfiPickQueued) : PickNotice

    data class Missing(val result: FfiPickResult) : PickNotice
}

/** The last word of all pages, since there is one place for it. */
internal class PickNotices {
    val shown = MutableStateFlow<PickNotice?>(null)

    /** The key of the page it is from. */
    var of: String? = null
}

private const val STILL_IN_SIGHT_MS = 1_000L

/** The Download options pages. One that is put away comes back as it was. */
class SourcePicks internal constructor(
    /** Runs on the main thread, as does everything here. */
    private val scope: CoroutineScope,
    /** A page stays open once everything is queued. */
    private val stays: Boolean = false,
    /** Whether the page that is open can be seen. */
    private val isInSight: () -> Boolean = { true },
    private val notices: PickNotices = PickNotices(),
    private val onQueued: (SourcePickFor, FfiPickQueued) -> Unit,
) {
    private inner class Page(var of: SourcePickFor) : SourcePickListener {
        lateinit var pick: SourcePickHandle

        override fun onChanged() {
            scope.launch { if (isShown()) show() }
        }

        override fun onAnswered(queued: FfiPickQueued?) {
            scope.launch {
                if (pages[of.key] !== this@Page) return@launch
                val bar = pick.view().bar
                if (queued != null && !stays) drop(this@Page) else if (isShown()) show()
                if (queued != null) {
                    tell(PickNotice.Queued(queued))
                    onQueued(of, queued)
                } else if (bar is FfiPickBar.Result && !(isShown() && isInSight())) {
                    tell(PickNotice.Missing(bar.result))
                }
            }
        }

        private fun tell(news: PickNotice) {
            notices.of = of.key
            notices.shown.value = news
        }

        private fun isShown() = pages[of.key] === this && current.value?.of == of

        fun show() {
            current.value = SourcePickUi(of, pick.view(), pick)
        }

        /** Not all of its songs are queued yet. */
        fun isUnderWay() = pick.view().hasOpenSongs
    }

    private val pages = mutableMapOf<String, Page>()
    private val current = MutableStateFlow<SourcePickUi?>(null)

    /** The page in sight. */
    val shown: StateFlow<SourcePickUi?> = current.asStateFlow()
    val notice: StateFlow<PickNotice?> = notices.shown.asStateFlow()

    /** A page that opens [byItself] starts anew, and never takes the place of one in sight. */
    internal fun open(core: CoreClient, of: SourcePickFor, byItself: Boolean = false) {
        if (byItself && current.value != null) return
        pages.values
            .filter { page -> (byItself || page.of.key != of.key) && !page.isUnderWay() }
            .forEach(::drop)
        val found = of.earlier.takeIf { it.isNotEmpty() }?.let { FfiPickFound(of.searchId, it) }
        val kept = pages[of.key]
        // The listener asked for these sources, so an older page does not hide them.
        val given = found?.takeUnless { byItself }
        if (given != null) kept?.of = of
        kept?.pick?.openedAgain(given)
        val page = kept ?: Page(of).also {
            it.pick = core.openSourcePick(of.target, found, it)
            pages[of.key] = it
        }
        current.value?.pick?.takeIf { it !== page.pick }?.putAway()
        page.show()
        takeMessageBack()
    }

    /** The view of the open page is shown again. */
    internal fun cameIntoSight() {
        current.value?.pick?.cameIntoSight()
        takeMessageBack()
    }

    /** The open page stays open, and nobody sees it. */
    internal fun wentOutOfSight() {
        current.value?.pick?.putAway()
    }

    /** What a message said of the page is on the page itself. */
    private fun takeMessageBack() {
        if (notices.of == current.value?.of?.key) dismissNotice()
    }

    fun hide() {
        current.value?.pick?.putAway()
        current.value = null
    }

    fun dismissNotice() {
        notices.shown.value = null
    }

    private fun drop(page: Page) {
        pages.remove(page.of.key)
        if (current.value?.of == page.of) hide()
        // Without the app nobody is left to wait for.
        if (!scope.isActive) return page.pick.close()
        // Its sheet may still take a tap before it is gone, and a closed page throws.
        scope.launch {
            delay(STILL_IN_SIGHT_MS)
            page.pick.close()
        }
    }

    internal fun clear() {
        pages.values.toList().forEach(::drop)
        notices.shown.value = null
    }
}

/** Shows that the songs [of] was opened for are downloading. */
internal fun AppUiState.downloading(of: SourcePickFor, songs: FfiPickQueued): AppUiState =
    when (val target = of.target) {
        is FfiPickTarget.Album -> copy(
            albumDownloadStates = albumDownloadStates + (
                of.key to AlbumDownloadState.InFlight(
                    trackedTransferKeys = songs.transfers.toSet(),
                    hasFiles = true,
                    albumTitle = target.title,
                    artist = target.artist,
                    albumId = target.id,
                )
                ),
        )
        is FfiPickTarget.Song -> copy(
            trackAcquireStates = trackAcquireStates + (
                of.key to TrackAcquireState.InFlight(
                    trackedTransferKeys = songs.transfers.toSet(),
                    hasFiles = true,
                    artist = target.artist,
                    title = target.title,
                    album = target.album,
                    recordingMbid = target.recordingMbid,
                    durationSecs = target.seconds?.toLong(),
                    catalogKey = target.key,
                    disc = target.disc,
                    position = target.position,
                    plays = null,
                )
                ),
        )
        is FfiPickTarget.Words -> this
    }
