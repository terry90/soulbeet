package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Test
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.QueueTrackMeta

class ShuffleQueueUiStateTest {

    private fun sampleTrack(id: String): FfiTrack = FfiTrack(
        id = id,
        title = "Track $id",
        artistId = "ar-$id",
        artistName = "Artist $id",
        albumId = "al-$id",
        albumName = "Album $id",
        trackNumber = 1L,
        discNumber = 1L,
        durationSecs = 180L,
        year = 2024,
        genre = "Electronic",
        coverArtId = null,
        sizeBytes = null,
        bitRate = null,
        suffix = "flac",
        contentType = "audio/flac",
        path = null,
        starred = false,
        userRating = 0L,
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = false,
        rgTrackGain = null,
        rgAlbumGain = null,
        rgTrackPeak = null,
        rgAlbumPeak = null,
        updatedAt = 0L,
    )

    @Test
    fun effectiveQueueEntriesAndActiveDisplayIndexFollowShuffleOrderLocally() {
        val tracks = listOf(
            sampleTrack("t0"),
            sampleTrack("t1"),
            sampleTrack("t2"),
            sampleTrack("t3"),
        )
        val metas = listOf(
            QueueTrackMeta("t0", isEndless = false),
            QueueTrackMeta("t1", isEndless = false),
            QueueTrackMeta("t2", isEndless = false),
            QueueTrackMeta("t3", isEndless = true, reasonLabel = "Similar vibe"),
        )
        // Shuffle order puts raw index 2 first (active), then raw 0, raw 1, then Endless raw 3.
        val shuffledState = AppUiState(
            playback = MediaPlaybackUiState(
                currentTrackId = "t2",
                queueTrackIds = listOf("t0", "t1", "t2", "t3"),
                queueTrackMetas = metas,
                shuffleOrder = listOf(2, 0, 1, 3),
                currentIndex = 2,
            ),
            shuffleEnabled = true,
            queueTracks = tracks,
        )

        assertEquals(0, shuffledState.effectiveActiveDisplayIndex)
        val entries = shuffledState.effectiveQueueEntries
        assertEquals(listOf("t2", "t0", "t1", "t3"), entries.map { it.track.id })
        assertEquals(listOf(2, 0, 1, 3), entries.map { it.index })
        assertEquals(listOf(0, 1, 2, 3), entries.map { it.displayIndex })
        assertEquals(listOf(false, false, false, true), entries.map { it.isEndless })
        assertEquals("Similar vibe", entries[3].reasonLabel)

        // When shuffle is turned off, linear order and raw active index are restored.
        val linearState = shuffledState.copy(
            playback = shuffledState.playback.copy(shuffleOrder = emptyList()),
            shuffleEnabled = false,
        )
        assertEquals(2, linearState.effectiveActiveDisplayIndex)
        assertEquals(listOf("t0", "t1", "t2", "t3"), linearState.effectiveQueueEntries.map { it.track.id })
        assertEquals(listOf(0, 1, 2, 3), linearState.effectiveQueueEntries.map { it.displayIndex })
    }
}
