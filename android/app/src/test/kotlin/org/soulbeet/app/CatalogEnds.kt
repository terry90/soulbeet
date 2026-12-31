package org.soulbeet.app

import org.soulbeet.core.FfiCatalogEnd
import org.soulbeet.core.FfiCatalogGap
import org.soulbeet.core.FfiCatalogMiss
import org.soulbeet.core.FfiCatalogTab
import org.soulbeet.core.FfiCatalogTabs
import org.soulbeet.core.FfiCatalogWhy
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiRemoteCatalogResults

/** What the core makes of an answer. Its library is not there in these tests. */
internal fun catalogEnd(
    why: FfiCatalogWhy,
    offersMusicBrainz: Boolean = why == FfiCatalogWhy.TIMED_OUT || why == FfiCatalogWhy.FAILED,
    wasMusicBrainz: Boolean = false,
    offersAll: Boolean = why == FfiCatalogWhy.OTHER_TAB,
    words: String = "static harbor",
) = FfiCatalogEnd(why, offersMusicBrainz, wasMusicBrainz, offersAll, words)

internal fun catalogMissed(why: FfiCatalogWhy) = FfiCatalogMiss.Missed(catalogEnd(why))

private val allOwned = catalogEnd(FfiCatalogWhy.ALL_OWNED)

/** Rows under every tab that is not named. */
internal fun catalogTabs(
    all: FfiCatalogEnd? = null,
    tracks: FfiCatalogEnd? = all,
    albums: FfiCatalogEnd? = all,
    artists: FfiCatalogEnd? = all,
    gap: FfiCatalogGap? = null,
    whenOwned: FfiCatalogEnd = allOwned,
): FfiCatalogTabs {
    fun tab(end: FfiCatalogEnd?) = FfiCatalogTab(end, end ?: whenOwned)
    return FfiCatalogTabs(tab(all), tab(tracks), tab(albums), tab(artists), gap)
}

internal fun catalogRows(
    tracks: List<FfiOnlineTrackMatch> = emptyList(),
    albums: List<FfiOnlineAlbumMatch> = emptyList(),
    artists: List<FfiOnlineArtistMatch> = emptyList(),
    tabs: FfiCatalogTabs = catalogTabs(),
) = FfiRemoteCatalogResults("static harbor", MUSICBRAINZ, false, tracks, albums, artists, tabs)

/** The whole answer, for tests that look only at how it ended. */
internal fun CatalogSearch.answered(tabs: FfiCatalogTabs) = answered(catalogRows(tabs = tabs))
