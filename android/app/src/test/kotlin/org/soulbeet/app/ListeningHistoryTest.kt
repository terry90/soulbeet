package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.media.MediaPlaybackUiState

class ListeningHistoryTest {
    @Test
    fun pausedRestoresAndPreviewsNeverCreateHistory() {
        val sampler = ListenSampler()
        val paused = MediaPlaybackUiState(currentTrackId = "song", positionMs = 12000)
        assertTrue(sampler.sample(paused, null, 1).isEmpty())
        assertTrue(sampler.sample(paused.copy(isPlaying = true, isPendingDiscovery = true), null, 2).isEmpty())
        assertTrue(sampler.sample(paused.copy(isPlaying = true, positionMs = 250), null, 3).isEmpty())
        assertTrue(sampler.sample(paused.copy(positionMs = 250), null, 4).isEmpty())
    }

    @Test
    fun switchingDirectlyBetweenBookmarksFlushesPreviousProgress() {
        val sampler = ListenSampler()
        val first = MediaPlaybackUiState(currentTrackId = "one", positionMs = 44120, isPlaying = true)
        assertEquals(44120uL, sampler.sample(first, "mix:drive", 1000).single().positionMs)
        assertTrue(sampler.sample(first.copy(positionMs = 50400), "mix:drive", 7280).isEmpty())
        val next = first.copy(currentTrackId = "two", positionMs = 108000)
        val points = sampler.sample(next, null, 7500)
        assertEquals(listOf(50400uL, 108000uL), points.map { it.positionMs })
        assertEquals("mix:drive", points.first().playlistId)
        assertEquals(110000uL, sampler.sample(next.copy(isPlaying = false, positionMs = 110000), null, 9500).single().positionMs)
    }

    @Test
    fun seekStaysWithTheSongAfterReorderOrRemoval() {
        val item = QuickResumeItem("pl:p", "List", "Song", null, false, "playlist:p", songId = "a", index = 2, positionMs = 8000)
        assertEquals(2 to 8000L, item.target(listOf("a", "b", "a")))
        assertEquals(1 to 8000L, item.target(listOf("b", "a")))
        assertEquals(0 to 0L, item.target(listOf("b", "c")))
        assertEquals(1 to 0L, item.copy(finishing = true).target(listOf("a", "b")))
    }
}
