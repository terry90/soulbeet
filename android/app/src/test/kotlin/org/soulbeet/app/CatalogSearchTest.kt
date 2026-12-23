package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiCatalogMiss
import org.soulbeet.core.FfiCatalogOutcome
import org.soulbeet.core.FfiCatalogOutcome.ALL_OWNED
import org.soulbeet.core.FfiCatalogOutcome.FOUND
import org.soulbeet.core.FfiCatalogOutcome.NOTHING
import org.soulbeet.core.FfiCatalogOutcome.OTHER_TAB
import org.soulbeet.core.FfiCatalogOutcome.UNANSWERED
import org.soulbeet.core.FfiCatalogOutcomes

/** The same rules as in the core, whose library is not there in these tests. */
class CatalogSearchTest {
    private val asked = CatalogSearch().begin(CatalogAsk("driftwood"))
    private val slow = asked.missed(CatalogMiss(CatalogTrouble.TIMED_OUT))
    private fun all(outcome: FfiCatalogOutcome) = FfiCatalogOutcomes(outcome, outcome, outcome, outcome)
    private fun CatalogSearch.why(tab: SearchFilter = SearchFilter.ALL) = end(tab)?.why

    @Test
    fun `every way to end has its own words`() {
        assertNull(CatalogSearch().end(SearchFilter.ALL))
        assertNull(asked.end(SearchFilter.ALL))
        assertNull(asked.answered(all(FOUND)).end(SearchFilter.ALL))
        assertEquals(CatalogWhy.Empty(NOTHING), asked.answered(all(NOTHING)).why())
        assertEquals(CatalogWhy.Empty(ALL_OWNED), asked.answered(all(ALL_OWNED)).why())
        for (trouble in CatalogTrouble.entries - CatalogTrouble.OFFLINE) {
            assertEquals(CatalogWhy.Missed(trouble), asked.missed(CatalogMiss(trouble)).why())
        }
        // The page says that Offline Only is on.
        assertNull(asked.missed(CatalogMiss(CatalogTrouble.OFFLINE)).end(SearchFilter.ALL))

        val partly = asked.answered(FfiCatalogOutcomes(FOUND, FOUND, UNANSWERED, OTHER_TAB))
        assertNull(partly.why(SearchFilter.TRACKS))
        assertEquals(CatalogWhy.Missed(CatalogTrouble.FAILED), partly.why(SearchFilter.ALBUMS))
        assertEquals(CatalogWhy.Empty(OTHER_TAB), partly.why(SearchFilter.ARTISTS))
        assertNotNull("that tab can try again too", partly.again())
    }

    @Test
    fun `an error of the core keeps its name`() {
        assertEquals(CatalogMiss(CatalogTrouble.TIMED_OUT, true), catalogMiss(FfiCatalogMiss.TimedOut(true)))
        assertEquals(CatalogMiss(CatalogTrouble.FAILED, false), catalogMiss(FfiCatalogMiss.Failed(false)))
        assertEquals(CatalogTrouble.NOT_CONNECTED, catalogMiss(FfiCatalogMiss.NotConnected()).trouble)
        assertEquals(CatalogTrouble.OFFLINE, catalogMiss(FfiCatalogMiss.Offline()).trouble)
        assertEquals(CatalogTrouble.NOT_THERE, catalogMiss(FfiCatalogMiss.NotThere()).trouble)
        assertEquals(CatalogTrouble.FAILED, catalogMiss(IllegalStateException()).trouble)
    }

    @Test
    fun `try again puts the same question once, and the card stays meanwhile`() {
        val asksAgain = slow.again()!!
        assertEquals(CatalogAsk("driftwood"), asksAgain.running)
        assertNull("a second press", asksAgain.again())
        assertNull(asksAgain.askMusicBrainz())
        assertEquals(slow.end(SearchFilter.ALL)!!.copy(asking = true), asksAgain.end(SearchFilter.ALL))
        assertNull(asksAgain.answered(all(FOUND)).end(SearchFilter.ALL))
        // Other words are a new question.
        assertNull(asksAgain.begin(CatalogAsk("codes")).end(SearchFilter.ALL))
    }

    @Test
    fun `MusicBrainz is offered only when it was not asked`() {
        fun offers(miss: CatalogMiss, provider: String? = null) =
            CatalogSearch().begin(CatalogAsk("driftwood", provider)).missed(miss).end(SearchFilter.ALL)!!.offersMusicBrainz
        assertTrue(offers(CatalogMiss(CatalogTrouble.TIMED_OUT)))
        assertTrue(offers(CatalogMiss(CatalogTrouble.FAILED)))
        assertFalse(offers(CatalogMiss(CatalogTrouble.FAILED, musicBrainzTried = true)))
        assertFalse(offers(CatalogMiss(CatalogTrouble.NOT_CONNECTED)))
        assertFalse(offers(CatalogMiss(CatalogTrouble.TIMED_OUT), MUSICBRAINZ))
    }

    @Test
    fun `the card stays as it is when MusicBrainz fails too`() {
        val asksOther = slow.askMusicBrainz()!!
        assertEquals(CatalogAsk("driftwood", MUSICBRAINZ), asksOther.running)
        assertTrue(asksOther.end(SearchFilter.ALL)!!.askingMusicBrainz)
        val both = asksOther.missed(CatalogMiss(CatalogTrouble.FAILED))
        assertEquals(slow.end(SearchFilter.ALL), both.end(SearchFilter.ALL))
        assertEquals("Try again keeps the first choice", CatalogAsk("driftwood"), both.again()!!.running)

        val nothing = asksOther.answered(all(NOTHING)).end(SearchFilter.ALL)!!
        assertTrue("there is a way back to the usual catalog", nothing.wasMusicBrainz)
    }

    @Test
    fun `what was found stays when a deeper search of the same words fails`() {
        val deeper = asked.answered(all(FOUND)).begin(CatalogAsk("driftwood", MUSICBRAINZ))
        val failed = deeper.missed(CatalogMiss(CatalogTrouble.FAILED))
        assertNotNull(failed.outcomes)
        assertEquals(CatalogWhy.Missed(CatalogTrouble.FAILED), failed.why())
        assertNull(asked.answered(all(FOUND)).begin(CatalogAsk("codes")).outcomes)
    }
}
