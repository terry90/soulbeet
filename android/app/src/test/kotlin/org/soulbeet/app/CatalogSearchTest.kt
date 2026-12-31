package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiCatalogGap
import org.soulbeet.core.FfiCatalogSection.ALBUMS
import org.soulbeet.core.FfiCatalogSection.ARTISTS
import org.soulbeet.core.FfiCatalogSection.TRACKS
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

    private fun rows(tracks: Int = 0, albums: Int = 0, artists: Int = 0) = catalogRows(
        List(tracks) { catalogSong("Song $it") }, List(albums) { catalogAlbum("Album $it") }, List(artists) { catalogArtist("Artist $it") },
    )

    @Test
    fun `later rows stand below those that are on the screen`() {
        val first = asked.answered(rows(tracks = 2, albums = 3).copy(pending = listOf(TRACKS, ARTISTS)))
        assertEquals(listOf(CatalogBlock(TRACKS, 0, 2), CatalogBlock(ALBUMS, 0, 3)), first.blocks)
        val whole = first.answered(rows(tracks = 5, albums = 3, artists = 1))
        assertEquals(first.blocks + listOf(CatalogBlock(ARTISTS, 0, 1), CatalogBlock(TRACKS, 2, 5)), whole.blocks)
        // Rows that follow their own kind go on without another heading.
        assertEquals(
            listOf(CatalogBlock(TRACKS, 0, 4)),
            asked.answered(rows(tracks = 2).copy(pending = listOf(TRACKS))).answered(rows(tracks = 4)).blocks,
        )
    }

    @Test
    fun `the last kind goes on under its heading before another one comes below it`() {
        val first = asked.answered(rows(tracks = 2).copy(pending = listOf(TRACKS, ARTISTS)))
        assertEquals(
            listOf(CatalogBlock(TRACKS, 0, 4), CatalogBlock(ARTISTS, 0, 1)),
            first.answered(rows(tracks = 4, artists = 1)).blocks,
        )
    }

    @Test
    fun `an answer that is there at once has artists then tracks then albums`() {
        val kinds = listOf(ARTISTS, TRACKS, ALBUMS)
        assertEquals(kinds, asked.answered(rows(2, 2, 2)).blocks.map { it.kind })
        val late = asked.answered(rows(tracks = 1).copy(pending = listOf(ALBUMS, ARTISTS))).answered(rows(1, 1, 1))
        assertEquals("other words begin anew", kinds, late.begin(CatalogAsk("codes")).answered(rows(1, 1, 1)).blocks.map { it.kind })
    }

    @Test
    fun `the same question keeps the rows where they are and another one does not`() {
        val part = asked.answered(rows(tracks = 2).copy(pending = listOf(ALBUMS, ARTISTS)))
        fun CatalogSearch.kinds() = answered(rows(2, 2, 2)).blocks.map { it.kind }
        assertEquals("Search on the keyboard", listOf(TRACKS, ARTISTS, ALBUMS), part.begin(CatalogAsk("static harbor")).kinds())
        assertEquals(listOf(TRACKS, ARTISTS, ALBUMS), part.again()!!.kinds())
        assertEquals(listOf(ARTISTS, TRACKS, ALBUMS), part.begin(CatalogAsk("static harbor", MUSICBRAINZ)).kinds())
        assertEquals(listOf(ARTISTS, TRACKS, ALBUMS), part.askMusicBrainz()!!.kinds())
    }

    @Test
    fun `a part says what it knows and leaves the rest open`() {
        val part = asked.answered(rows(tracks = 1).copy(pending = listOf(ALBUMS)))
        assertTrue(part.isRunning)
        assertEquals(listOf(ALBUMS), part.pending)
        assertNull("it still waits for them", part.gap(SearchFilter.ALL))
        val tabs = catalogTabs(tracks = catalogEnd(FfiCatalogWhy.FAILED), gap = FfiCatalogGap.TRACKS)
        val failed = asked.answered(rows(albums = 1).copy(tabs = tabs, pending = listOf(ARTISTS)))
        assertNull("what is missing is told at the end", failed.gap(SearchFilter.ALL))
        assertEquals(CatalogCard(catalogEnd(FfiCatalogWhy.FAILED)), failed.card(SearchFilter.TRACKS))
        assertEquals("the listener need not wait for the rest", CatalogAsk("static harbor"), failed.again()!!.running)
        val whole = failed.answered(rows(albums = 1).copy(tabs = tabs))
        assertEquals(FfiCatalogGap.TRACKS, whole.gap(SearchFilter.ALL))
        assertEquals(emptyList<Any>(), whole.pending)
        assertNull(whole.running)
    }
}
