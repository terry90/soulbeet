package org.soulbeet.app

import org.soulbeet.core.FfiCatalogMiss
import org.soulbeet.core.FfiCatalogOutcome
import org.soulbeet.core.FfiCatalogOutcomes

internal const val MUSICBRAINZ = "musicbrainz"

/** A question as it was put, so that Try again can put the same one. */
data class CatalogAsk(
    val query: String,
    /** Null leaves the choice to the server. */
    val provider: String? = null,
)

/** Why the catalog has no answer. */
enum class CatalogTrouble {
    TIMED_OUT,
    FAILED,

    /** No server, or none that knows this device. */
    NOT_CONNECTED,

    /** Offline Only is on. */
    OFFLINE,

    /** It answered that it does not have the album or artist asked for. */
    NOT_THERE,
}

data class CatalogMiss(
    val trouble: CatalogTrouble,
    /** Asking MusicBrainz would only repeat the question. */
    val musicBrainzTried: Boolean = false,
)

internal fun catalogMiss(error: Exception): CatalogMiss = when (error) {
    is FfiCatalogMiss.TimedOut -> CatalogMiss(CatalogTrouble.TIMED_OUT, error.musicbrainzTried)
    is FfiCatalogMiss.Failed -> CatalogMiss(CatalogTrouble.FAILED, error.musicbrainzTried)
    is FfiCatalogMiss.NotConnected -> CatalogMiss(CatalogTrouble.NOT_CONNECTED)
    is FfiCatalogMiss.Offline -> CatalogMiss(CatalogTrouble.OFFLINE)
    is FfiCatalogMiss.NotThere -> CatalogMiss(CatalogTrouble.NOT_THERE)
    else -> CatalogMiss(CatalogTrouble.FAILED)
}

/** Why there are no rows of the catalog to show. */
sealed interface CatalogWhy {
    data class Missed(val trouble: CatalogTrouble) : CatalogWhy

    /** It answered. Never FOUND or UNANSWERED. */
    data class Empty(val outcome: FfiCatalogOutcome) : CatalogWhy
}

/** What stands in the place of the rows. */
data class CatalogEnd(
    val why: CatalogWhy,
    val offersMusicBrainz: Boolean = false,
    /** Only MusicBrainz was asked, as the listener wanted. */
    val wasMusicBrainz: Boolean = false,
    /** Try again is on its way, and what was said before stays until then. */
    val asking: Boolean = false,
    val askingMusicBrainz: Boolean = false,
)

/** The catalog half of Search: what was asked, and what came back for exactly that. */
data class CatalogSearch(
    val ask: CatalogAsk? = null,
    val running: CatalogAsk? = null,
    /** What runs was asked before. */
    private val isRepeat: Boolean = false,
    val outcomes: FfiCatalogOutcomes? = null,
    val miss: CatalogMiss? = null,
) {
    val isRunning: Boolean get() = running != null

    /** Asks something new. */
    fun begin(next: CatalogAsk) = CatalogSearch(
        ask = next,
        running = next,
        outcomes = outcomes.takeIf { ask?.query == next.query },
    )

    /**
     * Asks again. What was said about the last answer stays until the next one is there. Null when
     * there was none yet or a question is already on its way.
     */
    fun again(): CatalogSearch? = ask?.let(::recover)

    /** Puts the words of a miss to MusicBrainz alone. */
    fun askMusicBrainz(): CatalogSearch? = ask?.let { recover(CatalogAsk(it.query, MUSICBRAINZ)) }

    private fun recover(next: CatalogAsk): CatalogSearch? =
        if (isRunning || miss == null && outcomes == null) null else copy(running = next, isRepeat = true)

    fun answered(what: FfiCatalogOutcomes) = CatalogSearch(ask = running ?: ask, outcomes = what)

    /** The card stays as it is when only the other way out of it failed. */
    fun missed(why: CatalogMiss) = copy(running = null, miss = if (running == ask) why else miss)

    /**
     * Null while there is nothing to say: rows to show, or no answer yet. [hasRows] is false when all
     * that was found stands above already, as part of the library.
     */
    fun end(tab: SearchFilter, hasRows: Boolean = true): CatalogEnd? {
        if (isRunning && !isRepeat) return null
        val outcome = outcomes?.under(tab)
        val why = when {
            // The page says that itself.
            miss?.trouble == CatalogTrouble.OFFLINE -> return null
            miss != null -> CatalogWhy.Missed(miss.trouble)
            outcome == null || outcome == FfiCatalogOutcome.FOUND && hasRows -> return null
            outcome == FfiCatalogOutcome.FOUND -> CatalogWhy.Empty(FfiCatalogOutcome.ALL_OWNED)
            outcome == FfiCatalogOutcome.UNANSWERED -> CatalogWhy.Missed(CatalogTrouble.FAILED)
            else -> CatalogWhy.Empty(outcome)
        }
        val wasMusicBrainz = ask?.provider == MUSICBRAINZ
        val couldAsk = miss?.trouble == CatalogTrouble.TIMED_OUT || miss?.trouble == CatalogTrouble.FAILED
        return CatalogEnd(
            why = why,
            offersMusicBrainz = couldAsk && miss?.musicBrainzTried == false && !wasMusicBrainz,
            wasMusicBrainz = wasMusicBrainz,
            asking = isRunning,
            askingMusicBrainz = isRunning && running != ask,
        )
    }
}

private fun FfiCatalogOutcomes.under(tab: SearchFilter): FfiCatalogOutcome = when (tab) {
    SearchFilter.ALL -> all
    SearchFilter.TRACKS -> tracks
    SearchFilter.ALBUMS -> albums
    SearchFilter.ARTISTS -> artists
}
