package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiTransferProblem
import java.io.File

class CatalogStatesTest {
    private val album = catalogAlbum("Driftwood Codes")
    private val song = catalogSong("Tidal Memory")

    /** The rule itself is tested in `lib/shared`, which reads the same table. */
    @Test
    fun theOrderIsTheOneOfTheSharedRule() {
        val cases = File("../../lib/shared/tests/standing_cases.txt").readLines().filterNot { it.startsWith("#") }
        assertTrue(cases.size > 20)
        for (case in cases) {
            val (asked, own, named, library, stands) = case.trim().split(Regex(" +"))
            val slot = catalogSlot(
                asked = Asked.valueOf(asked.uppercase()),
                own = when (own) {
                    "free" -> FfiStanding.Free
                    "getting" -> FfiStanding.Getting(null)
                    "ready" -> FfiStanding.Ready
                    "failed" -> FfiStanding.Failed(FfiTransferProblem.BAD_FILE)
                    "left" -> FfiStanding.NeedsMatch
                    else -> null
                },
                named = when (named) {
                    "yes" -> FfiStanding.Getting(null)
                    "left" -> FfiStanding.NotShown
                    else -> null
                },
                inLibrary = library == "yes",
            )
            val found = when (slot) {
                CatalogSlot.Get -> "free"
                is CatalogSlot.Getting -> "getting"
                CatalogSlot.Choose -> "choose"
                is CatalogSlot.Failed -> "failed"
                is CatalogSlot.InTransfers -> "left"
                CatalogSlot.Ready -> "ready"
            }
            assertEquals(case, stands, found)
        }
    }

    @Test
    fun whatSomebodyElseAskedForMarksOnlyWhatHasItsWholeName() {
        val getting = FfiStanding.Getting(42u)
        val states = AppUiState(
            transferSnapshot = transferList(
                songs = mapOf(song.nameKey!! to getting),
                albums = mapOf(nameKey("Hollow Pines", album.title) to getting),
            ),
        ).catalogStates
        assertEquals(CatalogSlot.Getting(42), states.of(song))
        assertEquals(CatalogSlot.Get, states.of(catalogSong("Tidal Memory (Live)")))
        assertEquals("another artist", CatalogSlot.Get, states.of(album))
        assertTrue(states.isListed(song))
        assertFalse(states.isListed(album))
        assertEquals(CatalogSlot.Getting(42), states.of(catalogAlbum(album.title, artist = "Hollow Pines")))
    }

    @Test
    fun oneSongInTheLibraryIsNotTheAlbum() {
        fun slot(songs: Long, inCatalog: UInt?) = AppUiState(albums = listOf(owned(songs)))
            .catalogStates.of(album.copy(trackCount = inCatalog))
        assertEquals(CatalogSlot.Get, slot(1L, 10u))
        assertEquals(CatalogSlot.Ready, slot(10L, 10u))
        assertEquals(CatalogSlot.Ready, slot(1L, null))
    }

    private fun owned(songs: Long) = FfiAlbum(
        id = "own", name = album.title, artistId = "a", artistName = album.artist, year = null, genre = null,
        songCount = songs, durationSecs = 0L, coverArtId = null, starred = false, createdAt = null, updatedAt = 0L,
        libraryKey = album.libraryKey,
    )
}
