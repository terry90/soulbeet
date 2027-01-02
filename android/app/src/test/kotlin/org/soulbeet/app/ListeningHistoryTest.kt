package org.soulbeet.app

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.cancel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiListen
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaRepository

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
    fun anAddedSongIsNotSavedAsAPlaceInTheMusicAroundIt() {
        val saved = mutableListOf<FfiListen>()
        SoulbeetCoreProvider.install(
            object : CoreClient by ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()) {
                override suspend fun listPlaylists() =
                    listOf(FfiPlaylist("pl-road", "Road", null, null, 2L, 360L, null, false, "user", null, null, false, 0L))
                override suspend fun recordListen(listen: FfiListen) {
                    saved += listen
                }
            },
        )
        val repository = SoulbeetMediaRepository.shared
        val scope = CoroutineScope(Dispatchers.Unconfined + Job())
        val songs = listOf("first", "added", "second")
        fun play(song: String, from: String) {
            repository.updateActiveTrack(
                trackId = song, title = song, artist = "", album = "", coverArtId = null, durationMs = 180_000L,
                queueTrackIds = songs, currentIndex = songs.indexOf(song), isPendingDiscovery = false, isStarred = false,
                userRating = 0, isOfflineCached = false, sourceLabel = from,
            )
            repository.updatePlaybackStatus(isPlaying = true, isBuffering = false, positionMs = 5_000L, durationMs = 180_000L, playWhenReady = true)
        }
        try {
            val history = ListeningHistory()
            history.observe(scope)
            for ((origin, name, playlist) in listOf(
                Triple(PlaybackOrigin.Playlist("pl-road"), "Road", "pl-road"),
                Triple(PlaybackOrigin.Mood("late_night_calm"), "Late Night Calm", null),
            )) {
                repository.reset()
                saved.clear()
                history.expect(PendingOriginDispatch(origin, name, songs))
                play("first", name)
                play("added", "Up Next")
                play("second", name)
                assertEquals(
                    listOf("first" to playlist, "added" to null, "second" to playlist),
                    saved.map { it.songId to it.playlistId }.distinct(),
                )
            }
        } finally {
            scope.cancel()
            SoulbeetCoreProvider.clear()
            repository.reset()
        }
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
