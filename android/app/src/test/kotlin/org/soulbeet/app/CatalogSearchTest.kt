package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiCatalogGap
import org.soulbeet.core.FfiCatalogWhy

/** Why a search ended is what the core says. Here is what of it is on the screen. */
class CatalogSearchTest {
    private val asked = CatalogSearch().begin(CatalogAsk("static harbor"))
    private val late = catalogEnd(FfiCatalogWhy.TIMED_OUT)
    private val slow = asked.missed(late)
    private fun CatalogSearch.end(tab: SearchFilter = SearchFilter.ALL) = card(tab)?.end

    @Test
    fun `each tab shows the end the core gave it`() {
        assertNull(CatalogSearch().end())
        assertNull(asked.end())
        assertEquals(late, slow.end())
        val artists = catalogEnd(FfiCatalogWhy.OTHER_TAB)
        val partly = asked.answered(catalogTabs(artists = artists))
        assertNull(partly.end())
        assertNull(partly.end(SearchFilter.TRACKS))
        assertEquals(artists, partly.end(SearchFilter.ARTISTS))
        assertEquals(FfiCatalogWhy.ALL_OWNED, partly.card(SearchFilter.TRACKS, hasRows = false)?.end?.why)
        assertNotNull("that tab can try again too", partly.again())
    }

    @Test
    fun `any other fault is no answer either`() {
        assertEquals(late, catalogMiss(catalogMissed(FfiCatalogWhy.TIMED_OUT), "static harbor"))
        val fault = catalogMiss(IllegalStateException(), "codes")
        assertEquals(FfiCatalogWhy.FAILED to "codes", fault.why to fault.words)
    }

    @Test
    fun `try again puts the same question once, and the card stays meanwhile`() {
        val asksAgain = slow.again()!!
        assertEquals(CatalogAsk("static harbor"), asksAgain.running)
        assertNull("a second press", asksAgain.again())
        assertNull(asksAgain.askMusicBrainz())
        assertEquals(CatalogCard(late, asking = true), asksAgain.card(SearchFilter.ALL))
        assertNull(asksAgain.answered(catalogTabs()).end())
        // Other words are a new question.
        assertNull(asksAgain.begin(CatalogAsk("codes")).end())
    }

    @Test
    fun `the card stays as it is when MusicBrainz fails too`() {
        val asksOther = slow.askMusicBrainz()!!
        assertEquals(CatalogAsk("static harbor", MUSICBRAINZ), asksOther.running)
        assertTrue(asksOther.card(SearchFilter.ALL)!!.askingMusicBrainz)
        val both = asksOther.missed(catalogEnd(FfiCatalogWhy.FAILED, offersMusicBrainz = false))
        assertEquals(late, both.end())
        assertEquals("Try again keeps the first choice", CatalogAsk("static harbor"), both.again()!!.running)
    }

    @Test
    fun `what was found stays when a deeper search of the same words fails`() {
        val found = asked.answered(catalogTabs())
        val failed = found.begin(CatalogAsk("static harbor", MUSICBRAINZ)).missed(catalogEnd(FfiCatalogWhy.FAILED))
        assertNotNull(failed.tabs)
        assertEquals(FfiCatalogWhy.FAILED, failed.end()?.why)
        assertNull(found.begin(CatalogAsk("codes")).tabs)
    }

    @Test
    fun `a part that is missing is told beside the rows until its answer is there`() {
        val partly = asked.answered(catalogTabs(albums = catalogEnd(FfiCatalogWhy.FAILED), gap = FfiCatalogGap.ALBUMS))
        assertEquals(FfiCatalogGap.ALBUMS, partly.gap(SearchFilter.ALL))
        assertNull("the tab has a card", partly.gap(SearchFilter.ALBUMS))
        assertEquals(FfiCatalogGap.ALBUMS, partly.again()!!.gap(SearchFilter.ALL))
        assertNull("the card says more", partly.again()!!.missed(late).gap(SearchFilter.ALL))
        assertNull(partly.begin(CatalogAsk("static harbor", MUSICBRAINZ)).gap(SearchFilter.ALL))
    }
}
