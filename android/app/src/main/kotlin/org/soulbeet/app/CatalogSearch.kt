package org.soulbeet.app

import org.soulbeet.core.FfiCatalogEnd
import org.soulbeet.core.FfiCatalogGap
import org.soulbeet.core.FfiCatalogMiss
import org.soulbeet.core.FfiCatalogTab
import org.soulbeet.core.FfiCatalogTabs
import org.soulbeet.core.FfiCatalogWhy

internal const val MUSICBRAINZ = "musicbrainz"

/** A question as it was put, so that Try again can put the same one. */
data class CatalogAsk(
    val query: String,
    /** Null leaves the choice to the server. */
    val provider: String? = null,
)

/** What the core says about an [error] it told. Any other fault is no answer to [words] either. */
internal fun catalogMiss(error: Exception, words: String): FfiCatalogEnd =
    (error as? FfiCatalogMiss.Missed)?.end ?: FfiCatalogEnd(
        why = FfiCatalogWhy.FAILED,
        offersMusicbrainz = false,
        wasMusicbrainz = false,
        offersAll = false,
        words = words,
    )

/** What stands in the place of the rows. */
data class CatalogCard(
    val end: FfiCatalogEnd,
    /** Try again is on its way, and what was said before stays until then. */
    val asking: Boolean = false,
    val askingMusicBrainz: Boolean = false,
)

/** The catalog half of Search: what was asked, and what the core made of the answer to exactly that. */
data class CatalogSearch(
    val ask: CatalogAsk? = null,
    val running: CatalogAsk? = null,
    /** What runs was asked before. */
    private val isRepeat: Boolean = false,
    val tabs: FfiCatalogTabs? = null,
    val miss: FfiCatalogEnd? = null,
) {
    val isRunning: Boolean get() = running != null
    private val isNew: Boolean get() = isRunning && !isRepeat

    /** Asks something new. */
    fun begin(next: CatalogAsk) = CatalogSearch(
        ask = next,
        running = next,
        tabs = tabs.takeIf { ask?.query == next.query },
    )

    /**
     * Asks again. What was said about the last answer stays until the next one is there. Null when
     * there was none yet or a question is already on its way.
     */
    fun again(): CatalogSearch? = ask?.let(::recover)

    /** Puts the words of a miss to MusicBrainz alone. */
    fun askMusicBrainz(): CatalogSearch? = ask?.let { recover(CatalogAsk(it.query, MUSICBRAINZ)) }

    private fun recover(next: CatalogAsk): CatalogSearch? =
        if (isRunning || miss == null && tabs == null) null else copy(running = next, isRepeat = true)

    fun answered(what: FfiCatalogTabs) = CatalogSearch(ask = running ?: ask, tabs = what)

    /** The card stays as it is when only the other way out of it failed. */
    fun missed(why: FfiCatalogEnd) = copy(running = null, miss = if (running == ask) why else miss)

    /**
     * Null while there is nothing to say: rows to show, or no answer yet. [hasRows] is false when all
     * that was found stands above already, as part of the library.
     */
    fun card(tab: SearchFilter, hasRows: Boolean = true): CatalogCard? {
        if (isNew) return null
        val under = tabs?.under(tab)
        val end = miss ?: (if (hasRows) under?.end else under?.endWhenOwned) ?: return null
        return CatalogCard(end, asking = isRunning, askingMusicBrainz = isRunning && running != ask)
    }

    /** The kinds that are missing beside the rows of [tab]. Null while a card says more. */
    fun gap(tab: SearchFilter): FfiCatalogGap? =
        tabs?.gap?.takeIf { tab == SearchFilter.ALL && miss == null && !isNew }
}

private fun FfiCatalogTabs.under(tab: SearchFilter): FfiCatalogTab = when (tab) {
    SearchFilter.ALL -> all
    SearchFilter.TRACKS -> tracks
    SearchFilter.ALBUMS -> albums
    SearchFilter.ARTISTS -> artists
}
