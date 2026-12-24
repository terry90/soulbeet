package org.soulbeet.app.tv

import androidx.media3.common.Player
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.soulbeet.app.AppUiState
import org.soulbeet.app.sampleTrack
import org.soulbeet.media.MediaPlaybackUiState

class TvPlayerTest {
    private val songs = listOf("a", "b", "a", "c").map { sampleTrack(it, it, "Artist") }
    private val playback = MediaPlaybackUiState(
        currentTrackId = "a",
        currentIndex = 2,
        queueTrackIds = songs.map { it.id },
        shuffleOrder = listOf(2, 1, 3, 0),
    )
    private val state = AppUiState(playback = playback, queueTracks = songs)

    @Test
    fun upcomingSongUsesTheCurrentOccurrenceAndTheActualShuffleOrder() {
        assertEquals("c", state.tvNextTrack()?.id)
        assertEquals("b", state.copy(shuffleEnabled = true).tvNextTrack()?.id)
        assertEquals("a", state.copy(repeatMode = Player.REPEAT_MODE_ONE).tvNextTrack()?.id)
    }

    @Test
    fun onlyRepeatAllWrapsAtTheEndOfTheShuffledQueue() {
        val end = state.copy(
            playback = playback.copy(currentIndex = 0, shuffleOrder = listOf(3, 2, 1, 0)),
            shuffleEnabled = true,
        )
        assertNull(end.tvNextTrack())
        assertEquals("c", end.copy(repeatMode = Player.REPEAT_MODE_ALL).tvNextTrack()?.id)
    }

    @Test
    fun doNotDisplayTheOldSongWhileReceivingANewQueue() {
        val changed = playback.copy(queueTrackIds = listOf("a", "b", "a", "new"))
        assertNull(state.copy(playback = changed).tvNextTrack())
        assertNull(state.copy(playback = playback.copy(currentIndex = -1)).tvNextTrack())
        assertNull(state.copy(playback = playback.copy(shuffleOrder = emptyList()), shuffleEnabled = true).tvNextTrack())
    }
}
