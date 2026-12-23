package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.ImportWay
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.key
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportTags
import org.soulbeet.core.FfiMatchKind

class MatchDraftTest {
    private val r1 = edition("r1")
    private val r2 = edition("r2")
    private fun many(count: Int) = matches(*(1..count).map { edition("r$it") }.toTypedArray())

    @Test
    fun nothingIsChosenBeforehandNotEvenASingleMatch() {
        assertNull(MatchDraft.of(matches(r1)).choice(ImportWay.MATCH))
    }

    @Test
    fun aPickIsKeptBySourceAndIdWhenTheMatchesLoadInAnotherOrder() {
        val draft = MatchDraft.of(matches(r1, r2)).copy(picked = r2.key).refill(matches(r2, r1))
        assertEquals(FfiImportChoice.Candidate("MusicBrainz", "r2"), draft.choice(ImportWay.MATCH))
        val other = draft.refill(matches(r1, edition("r2", source = "Discogs")))
        assertNull(other.choice(ImportWay.MATCH))
        assertEquals("says so at its button", ImportWay.MATCH, other.asked)
        assertFalse(other.hasLostWay)
    }

    @Test
    fun aPickThatIsGoneWithEveryMatchHasNoButtonLeftToSayItAt() {
        val picked = MatchDraft.of(matches(r1, r2)).copy(picked = r2.key)
        for (none in listOf(matches(), matches(missingTags = true))) {
            val left = picked.refill(none)
            assertEquals(null to ImportWay.MATCH, left.picked to left.asked)
            assertTrue(left.hasLostWay)
            assertFalse("about a way that is here", left.copy(asked = ImportWay.LINK).hasLostWay)
        }
        assertFalse(MatchDraft.of(matches()).hasLostWay)
    }

    @Test
    fun nothingChosenForAnAlbumIsKeptForASongOfTheSameName() {
        val tags = FfiImportTags("Mira Vale", "Cold Frame", "Night Garden", null)
        val song = matches(recording("s1", "Night Garden", 2021, "US"), kind = FfiMatchKind.TRACK, missingTags = true, tags = tags)
        val album = MatchDraft.of(matches(r1, r2))
            .copy(picked = r2.key, link = "typed", asked = ImportWay.SEPARATELY, showsAll = true)
        assertEquals(MatchDraft.of(song), album.refill(song))
        assertEquals(tags, album.refill(song).tags)
        // An import that was taken leaves nothing for the next one either.
        assertEquals(MatchDraft.of(matches(r1)), album.copy(isSent = true).refill(matches(r1)))
    }

    @Test
    fun whatWasTypedStaysWhenTheMatchesLoadAgain() {
        val typed = FfiImportTags("Typed", "", "By hand", "1999")
        val draft = MatchDraft.of(matches(r1)).copy(link = "typed", tags = typed).refill(matches(r2))
        assertEquals("typed" to typed, draft.link to draft.tags)
    }

    @Test
    fun upToSixMatchesShowAtOnceAndFromSevenOnTheFirstFive() {
        assertEquals(listOf(1, 5, 6, 5, 5), listOf(1, 5, 6, 7, 20).map { MatchDraft.of(many(it)).shown.size })
        val all = MatchDraft.of(many(7)).copy(showsAll = true)
        assertEquals(7, all.refill(many(7)).shown.size)
        val late = MatchDraft.of(many(6)).copy(picked = edition("r6").key)
        assertEquals("never out of sight", 7, late.refill(many(7)).shown.size)
        assertEquals(5, late.copy(picked = r1.key).refill(many(7)).shown.size)
    }

    @Test
    fun matchesLeadThenMissingTagsAndALinkWhenThereIsNothingElse() {
        fun ways(draft: MatchDraft) = listOf(draft.lead) + draft.otherWays
        val (match, link, tags, separately) = ImportWay.entries
        assertEquals(listOf(match, link, tags, separately), ways(MatchDraft.of(matches(r1))))
        assertEquals(listOf(link, tags, separately), ways(MatchDraft.of(matches())))
        assertEquals(listOf(tags, link, separately), ways(MatchDraft.of(matches(missingTags = true))))
        assertEquals(listOf(link, tags), ways(MatchDraft.of(matches(kind = FfiMatchKind.TRACK))))
    }

    @Test
    fun filesWithoutTagsThatHaveMatchesOpenWithTheTagsBelow() {
        val draft = MatchDraft.of(matches(r1, missingTags = true))
        assertTrue(draft.waysOpen)
        assertEquals(ImportWay.TAGS, draft.openWay)
        // Closed by its listener, it stays closed.
        assertFalse(draft.copy(waysOpen = false).refill(matches(r1, missingTags = true)).waysOpen)
        assertFalse(MatchDraft.of(matches(missingTags = true)).waysOpen)
        // Come to the front, it is not open below as well.
        assertNull(draft.refill(matches(missingTags = true)).openWay)
    }

    @Test
    fun oneWayIsOpenAtATime() {
        val draft = MatchDraft.of(matches(r1)).toggleWay(ImportWay.LINK).toggleWay(ImportWay.TAGS)
        assertEquals(ImportWay.TAGS, draft.openWay)
        assertNull(draft.toggleWay(ImportWay.TAGS).openWay)
    }

    @Test
    fun aLinkAndTagsAreSentTrimmedAndOnlyWhenTheyAreComplete() {
        val album = MatchDraft.of(matches()).copy(link = " ", tags = FfiImportTags(" Duo ", " Solo ", null, " "))
        assertNull(album.choice(ImportWay.LINK))
        assertEquals(FfiImportChoice.MusicBrainz("x/1"), album.copy(link = " x/1 ").choice(ImportWay.LINK))
        assertNull(album.choice(ImportWay.TAGS))
        val live = album.tags.copy(album = " Live ")
        assertEquals(
            FfiImportChoice.AsIsWithTags("Duo", "", "Live", albumArtist = "Duo", year = null),
            album.copy(tags = live).choice(ImportWay.TAGS),
        )
        val song = MatchDraft.of(matches(kind = FfiMatchKind.TRACK)).copy(tags = live)
        assertEquals(
            FfiImportChoice.AsIsWithTags("Duo", "Solo", "Live", albumArtist = null, year = null),
            song.choice(ImportWay.TAGS),
        )
        assertNull(song.copy(tags = live.copy(artist = " ")).choice(ImportWay.TAGS))
    }

    @Test
    fun theButtonThatAskedSaysThatItWorksWhileItIsInSight() {
        val draft = MatchDraft.of(matches(r1)).copy(waysOpen = true, asked = ImportWay.LINK)
        assertEquals(ImportWay.MATCH, draft.workingWay)
        assertEquals(ImportWay.LINK, draft.toggleWay(ImportWay.LINK).workingWay)
        val separately = draft.copy(asked = ImportWay.SEPARATELY)
        assertEquals(ImportWay.SEPARATELY, separately.workingWay)
        assertEquals(ImportWay.MATCH, separately.copy(waysOpen = false).workingWay)
    }

    @Test
    fun sourcesAreNamedOnlyWhenTheMatchesMixThem() {
        assertFalse(MatchDraft.of(matches(r1, r2)).mixesSources)
        assertTrue(MatchDraft.of(matches(r1, edition("r1", source = "Discogs"))).mixesSources)
    }
}
