package org.soulbeet.app

import org.soulbeet.core.FfiCatalogEnd
import org.soulbeet.core.FfiCatalogGap
import org.soulbeet.core.FfiCatalogMiss
import org.soulbeet.core.FfiCatalogSection
import org.soulbeet.core.FfiCatalogTab
import org.soulbeet.core.FfiCatalogTabs
import org.soulbeet.core.FfiCatalogWhy
import org.soulbeet.core.FfiRemoteCatalogResults
import org.soulbeet.core.FfiSearchResults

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

/** Rows of one [kind] that came together: those from [from] up to [until] among all of that kind. */
data class CatalogBlock(val kind: FfiCatalogSection, val from: Int, val until: Int)

private val KindsFromTheTop = listOf(FfiCatalogSection.ARTISTS, FfiCatalogSection.TRACKS, FfiCatalogSection.ALBUMS)

/** Rows that follow their own kind go on in its block. */
internal fun MutableList<CatalogBlock>.goOnWith(block: CatalogBlock) {
    val last = lastOrNull()
    if (last?.kind == block.kind) this[lastIndex] = last.copy(until = block.until) else this += block
}

/** The rows in the order of the page. What is new stands below [shown], so that nothing there moves. */
internal fun arrangedBelow(shown: List<CatalogBlock>, rows: (FfiCatalogSection) -> Int): List<CatalogBlock> {
    val page = shown.mapNotNull { block ->
        block.copy(until = minOf(block.until, rows(block.kind))).takeIf { it.from < it.until }
    }.toMutableList()
    // The last kind goes on before another one comes below it.
    val last = page.lastOrNull()?.kind
    for (kind in KindsFromTheTop.sortedByDescending { it == last }) {
        val from = page.lastOrNull { it.kind == kind }?.until ?: 0
        val until = rows(kind)
        if (from < until) page.goOnWith(CatalogBlock(kind, from, until))
    }
    return page
}

internal fun FfiSearchResults?.catalogRowsOf(kind: FfiCatalogSection): Int = when (kind) {
    FfiCatalogSection.TRACKS -> this?.onlineTracks
    FfiCatalogSection.ALBUMS -> this?.onlineAlbums
    FfiCatalogSection.ARTISTS -> this?.onlineArtists
}?.size ?: 0

private fun FfiRemoteCatalogResults.rowsOf(kind: FfiCatalogSection): Int = when (kind) {
    FfiCatalogSection.TRACKS -> tracks
    FfiCatalogSection.ALBUMS -> albums
    FfiCatalogSection.ARTISTS -> artists
}.size

/** The catalog half of Search: what was asked, and what the core made of the answer to exactly that. */
data class CatalogSearch(
    val ask: CatalogAsk? = null,
    val running: CatalogAsk? = null,
    /** What runs was asked before. */
    private val isRepeat: Boolean = false,
    val tabs: FfiCatalogTabs? = null,
    val miss: FfiCatalogEnd? = null,
    /** Still looked up. [tabs] says nothing of these kinds. */
    val pending: List<FfiCatalogSection> = emptyList(),
    /** The rows as they stand on the page, those of the last answer until the next one is there. */
    val blocks: List<CatalogBlock> = emptyList(),
    /** The question that brought [blocks]. */
    private val blocksOf: CatalogAsk? = null,
) {
    val isRunning: Boolean get() = running != null

    /** A part of the answer is there, and the rest on its way. */
    val isPartlyThere: Boolean get() = pending.isNotEmpty()

    /** Nothing of the answer is there yet. */
    val isWaiting: Boolean get() = isRunning && !isPartlyThere
    private val isNew: Boolean get() = isWaiting && !isRepeat

    /** Rows of [tab] may still come. */
    private fun awaits(tab: SearchFilter): Boolean =
        if (tab == SearchFilter.ALL) isPartlyThere else tab.kind in pending

    /** Asks something new. */
    fun begin(next: CatalogAsk) = CatalogSearch(
        ask = next,
        running = next,
        tabs = tabs.takeIf { ask?.query == next.query },
        blocks = blocks,
        blocksOf = blocksOf,
    )

    /**
     * Asks again. What was said about the last answer stays until the next one is there. Null when
     * there was none yet or a question is already on its way.
     */
    fun again(): CatalogSearch? = ask?.let(::recover)

    /** Puts the words of a miss to MusicBrainz alone. */
    fun askMusicBrainz(): CatalogSearch? = ask?.let { recover(CatalogAsk(it.query, MUSICBRAINZ)) }

    private fun recover(next: CatalogAsk): CatalogSearch? =
        if (isWaiting || miss == null && tabs == null) null else copy(running = next, isRepeat = true, pending = emptyList())

    /** [found] is the whole answer or the part of it that is there. */
    fun answered(found: FfiRemoteCatalogResults): CatalogSearch {
        val asked = running ?: ask
        return CatalogSearch(
            ask = asked,
            running = asked.takeIf { found.pending.isNotEmpty() },
            tabs = found.tabs,
            pending = found.pending,
            blocks = arrangedBelow(if (asked == blocksOf && tabs != null) blocks else emptyList(), found::rowsOf),
            blocksOf = asked,
        )
    }

    /** The card stays as it is when only the other way out of it failed. */
    fun missed(why: FfiCatalogEnd) =
        copy(running = null, miss = if (running == ask) why else miss, pending = emptyList())

    /**
     * Null while there is nothing to say: rows to show, or no answer yet. [hasRows] is false when all
     * that was found stands above already, as part of the library.
     */
    fun card(tab: SearchFilter, hasRows: Boolean = true): CatalogCard? {
        if (isNew || awaits(tab)) return null
        val under = tabs?.under(tab)
        val end = miss ?: (if (hasRows) under?.end else under?.endWhenOwned) ?: return null
        return CatalogCard(end, asking = isWaiting, askingMusicBrainz = isWaiting && running != ask)
    }

    /** The kinds that are missing beside the rows of [tab]. Null while a card says more, or more rows come. */
    fun gap(tab: SearchFilter): FfiCatalogGap? =
        tabs?.gap?.takeIf { tab == SearchFilter.ALL && miss == null && !isNew && !isPartlyThere }
}

/** The rows it shows. Null for all of them. */
internal val SearchFilter.kind: FfiCatalogSection?
    get() = when (this) {
        SearchFilter.ALL -> null
        SearchFilter.TRACKS -> FfiCatalogSection.TRACKS
        SearchFilter.ALBUMS -> FfiCatalogSection.ALBUMS
        SearchFilter.ARTISTS -> FfiCatalogSection.ARTISTS
    }

private fun FfiCatalogTabs.under(tab: SearchFilter): FfiCatalogTab = when (tab) {
    SearchFilter.ALL -> all
    SearchFilter.TRACKS -> tracks
    SearchFilter.ALBUMS -> albums
    SearchFilter.ARTISTS -> artists
}
