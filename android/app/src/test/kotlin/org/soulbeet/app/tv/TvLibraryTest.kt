package org.soulbeet.app.tv

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.core.FfiPlaylist

class TvLibraryTest {
    private fun playlist(id: String, kind: String = "user", slug: String? = null) = FfiPlaylist(
        id = id, name = id, kind = kind, slug = slug, comment = null, owner = "me",
        songCount = 10L, durationSecs = 1_800L, coverArtId = "art-$id", isSmart = kind == "smart",
        changedAt = null, offlinePriority = false, updatedAt = 0L,
    )

    private fun mix(slug: String, playlistId: String? = null) = ContextualMixUi(
        slug = slug, kind = "moment", i18nKey = "", title = "Mix $slug", subtitle = "",
        countryCode = null, localPct = null, ownedPct = 100, offlinePriority = false,
        excludeFromCoreTaste = false, steering = CultureSteeringOption.BALANCED,
        activeFrom = null, activeUntil = null, expiresAt = null,
        navidromePlaylistId = playlistId, trackCount = 20, targetTracks = 20,
    )

    @Test
    fun leavingOrPlayingSomethingElseCancelsASlowMix() = runTest {
        val player = TvCardPlayer(this)
        val library = tvLibrary(listOf(playlist("local")), listOf(mix("drive")))
        val played = mutableListOf<String>()
        for (back in listOf(false, true)) {
            val loading = CompletableDeferred<Unit>()
            val response = CompletableDeferred<Unit>()
            player.play(library.mixes.single(), { error("Expected to fetch") }) {
                loading.complete(Unit)
                response.await()
                played += it.slug
            }
            loading.await()
            assertTrue(player.loading)
            if (back) player.cancel()
            else player.play(library.playlists.single(), { played += it.id }) { error("Expected local") }
            assertFalse(player.loading)
            response.complete(Unit)
            testScheduler.runCurrent()
            assertEquals(listOf("local"), played)
        }
    }

    @Test
    fun personalAndSmartPlaylistsKeepTheirArtworkAndHaveNoCarRowLimit() {
        val personal = List(120) { playlist("p$it") } +
            playlist("smart", "smart").copy(name = "Drive Mix")
        val library = tvLibrary(
            personal + listOf(
                playlist("empty").copy(songCount = 0L), playlist("p3"), playlist(""),
                playlist("daily", "moment", "taste_island_core_1"),
                playlist("winter", "seasonal", "winter_holiday"),
                playlist("radar", "discovery", "weekly_radar"),
                playlist("deep", "rolling", "adventurous"),
            ),
            emptyList(),
        )
        assertEquals(personal.map { it.id }, library.playlists.map { it.id })
        assertEquals("art-smart", library.playlists.last().coverArtId)
        assertNull(library.playlists.last().sleeve)
        assertEquals(listOf("daily", "winter", "radar", "deep"), library.mixes.map { it.id })
    }

    @Test
    fun favoritesStandFirstAndOnlyWhileThereAreSome() {
        val mine = listOf(playlist("mine"))
        assertEquals(listOf("mine"), tvLibrary(mine, emptyList()).playlists.map { it.id })
        val cards = tvLibrary(mine, emptyList(), favorites = "Favorites").playlists
        assertEquals(listOf(FAVORITES_CARD, "mine"), cards.map { it.id })
        assertEquals("Favorites", cards.first().title)
    }

    @Test
    fun exactPlaylistWinsOverSyntheticAndAliasMatches() {
        val library = tvLibrary(
            listOf(
                playlist("alias", "moment", "drive_mix"),
                playlist("mix:drive", "moment", "drive"),
                playlist("real", "moment", "drive"),
            ),
            listOf(mix("drive", "real"), mix("drive-mix"), mix("duplicate", "real")),
        )
        val card = library.mixes.single()
        assertEquals("real", card.id)
        assertEquals("real", card.mix?.navidromePlaylistId)
    }

    @Test
    fun staleOrEmptyServerPlaylistUsesTheMaterializedRawSlugFirst() {
        val slug = "mix.seasonal.winter-holiday"
        val library = tvLibrary(
            listOf(
                playlist("old", "seasonal", "christmas").copy(songCount = 0L),
                playlist("other", "seasonal", "winter_holiday"),
                playlist("mix:$slug", "seasonal"),
            ),
            listOf(mix(slug, "old")),
        )
        val card = library.mixes.single()
        assertEquals("mix:$slug", card.id)
        assertEquals(card.id, card.mix?.navidromePlaylistId)
        assertEquals("winter_holiday", card.sleeve)
    }

    @Test
    fun normalizedOrAliasedCuratedMixCanBackAContextualCard() {
        val library = tvLibrary(
            listOf(
                playlist("mine", "user", "balanced"),
                playlist("other", "discovery", "weekly_radar"),
                playlist("late", "moment", "late_night"),
            ),
            listOf(mix("mix.rolling.BALANCED", "missing"), mix("Late-Night")),
        )
        assertEquals(listOf("mine"), library.playlists.map { it.id })
        assertEquals(listOf("other", "late"), library.mixes.map { it.mix?.navidromePlaylistId })
    }

    @Test
    fun missingBackingPlaylistRequestsTracksBySlugAndLeavesPersonalNamesAlone() {
        val library = tvLibrary(
            listOf(playlist("mine").copy(name = "Drive Mix"), playlist("my-smart", "smart", "drive")),
            listOf(mix("drive", "deleted"), mix("duplicate", "deleted")),
        )
        assertEquals(2, library.playlists.size)
        val card = library.mixes.single()
        assertEquals("mix:drive", card.id)
        assertEquals("drive", card.mix?.slug)
        assertNull(card.mix?.navidromePlaylistId)
    }

    @Test
    fun hideEmptyAndPreparingMixesEvenWhenAStalePlaylistIsCached() {
        val library = tvLibrary(
            listOf(
                playlist("queued", "moment", "drive"),
                playlist("noel", "seasonal", "winter_holiday"),
                playlist("empty", "moment", "focus").copy(songCount = 0L),
            ),
            listOf(
                mix("drive", "queued").copy(preparationState = "preparing"),
                mix("christmas").copy(trackCount = 0), mix(" "),
            ),
        )
        assertTrue(library.mixes.isEmpty())
    }

    @Test
    fun aliasesCollapseButIndependentTasteIslandsAndCustomSlugsSurvive() {
        val slugs = listOf("taste_island_core_1", "taste_island_core_2", "custom_one", "custom_two")
        val library = tvLibrary(
            listOf(playlist("old", "seasonal", "noel"), playlist("legacy", "moment").copy(name = "Daily Mix 2")),
            listOf(mix("christmas"), mix("mix.seasonal.winter-holiday")) +
                slugs.map { mix(it).copy(title = "Same title") },
        )
        assertEquals(listOf("christmas") + slugs, library.mixes.map { it.mix?.slug })
    }
}
