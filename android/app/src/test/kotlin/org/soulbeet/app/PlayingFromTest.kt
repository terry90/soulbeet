package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.core.FfiAlbum
import org.soulbeet.media.MediaPlaybackUiState

/** What a Play button knows about the music in the player. */
class PlayingFromTest {
    private fun mix(slug: String, playlist: String? = "pl-$slug") = ContextualMixUi(
        slug = slug, kind = "moment", i18nKey = "", title = slug, subtitle = "", countryCode = null, localPct = null, ownedPct = 100,
        offlinePriority = false, excludeFromCoreTaste = false, steering = CultureSteeringOption.BALANCED, activeFrom = null,
        activeUntil = null, expiresAt = null, navidromePlaylistId = playlist, trackCount = 12, targetTracks = 25,
    )

    private fun album(id: String, name: String) = FfiAlbum(
        id = id, name = name, artistId = "hollow-pines", artistName = "Hollow Pines", year = 2024, genre = null, songCount = 3L,
        durationSecs = 600L, coverArtId = null, starred = false, createdAt = null, updatedAt = 0L,
    )

    private fun loaded(origin: PlaybackOrigin, label: String, playing: Boolean = true) =
        queueState(listOf("Moth Lantern", "Wisteria"), playing = 1).let {
            it.copy(playbackOrigin = origin, playback = it.playback.copy(sourceLabel = label, isPlaying = playing, playWhenReady = playing))
        }

    @Test
    fun aPausedMixIsStillTheOneInThePlayer() {
        val origin = PlaybackOrigin.Mix("late_night", "pl-late_night")
        val playing = loaded(origin, "Late Night")
        assertTrue(playing.playsMix(mix("late_night")))
        val paused = loaded(origin, "Late Night", playing = false)
        assertTrue(paused.holdsMix(mix("late_night")))
        assertFalse("its card shows Play", paused.playsMix(mix("late_night")))
        assertNull(paused.activePlayingMixSlug)
        assertFalse(playing.holdsMix(mix("deep_cuts")))
        assertFalse("the same sleeve on another mix", playing.holdsMix(mix("late_night", playlist = "pl-other")))
    }

    @Test
    fun itPlaysAlsoWhileTheNextSongLoads() {
        val state = loaded(PlaybackOrigin.Mix("late_night", null), "Late Night")
        val loading = state.copy(playback = state.playback.copy(isPlaying = false, playWhenReady = true, isBuffering = true))
        assertTrue(loading.playsMix(mix("late_night")))
        assertTrue(loading.playsSong("wisteria"))
        assertFalse(loading.playsSong("moth lantern"))
        assertFalse(loading.playsSong(null))
    }

    @Test
    fun anAlbumPlaysOnlyWhenTheQueueCameFromIt() {
        val garden = album("night-garden", "Night Garden")
        assertTrue(loaded(PlaybackOrigin.NonMix, "Night Garden").playsAlbum(garden))
        assertFalse("one of its songs in a search", loaded(PlaybackOrigin.NonMix, "Search").holdsAlbum(garden))
        assertFalse("another album of that name", loaded(PlaybackOrigin.NonMix, "Night Garden").holdsAlbum(album("al-2", "Night Garden")))
        assertFalse(
            "a playlist of that name",
            loaded(PlaybackOrigin.Playlist("pl-1"), "Night Garden").holdsAlbum(garden),
        )
        val paused = loaded(PlaybackOrigin.NonMix, "Night Garden", playing = false)
        assertTrue(paused.holdsAlbum(garden))
        assertFalse(paused.playsAlbum(garden))
        assertFalse(paused.holdsAlbum(null))
    }

    @Test
    fun aMoodIsTheOneThatWasPressed() {
        val state = loaded(PlaybackOrigin.Mood("focus"), "Focus")
        assertTrue(state.holdsMood("focus"))
        assertFalse(state.holdsMood("chill"))
        assertFalse("a mix with the name of the mood", state.holdsMix(mix("focus")))
    }

    @Test
    fun aQueueThatIsEditedStaysFromItsMix() {
        val origin = PlaybackOrigin.Mix("late_night", "pl-late_night")
        val before = loaded(origin, "Late Night").playback
        val edited = before.copy(queueTrackIds = before.queueTrackIds + "paper boats")
        assertEquals(origin to null, reconcilePlaybackOrigin(origin, null, before, edited))
        val replaced = before.copy(currentTrackId = "slow orbit", queueTrackIds = listOf("slow orbit"))
        assertEquals(PlaybackOrigin.UnknownExternal to null, reconcilePlaybackOrigin(origin, null, before, replaced))
    }

    @Test
    fun onlyTheNextSongOfTheSameQueueGoesOn() {
        val before = MediaPlaybackUiState(currentTrackId = "s1", sourceLabel = "Focus", queueTrackIds = listOf("s1", "s2", "s1"))
        val added = before.copy(currentTrackId = "s2", currentIndex = 1, sourceLabel = "Endless")
        assertTrue(added.goesOnFrom(before))
        assertTrue("the same song once more", before.copy(currentIndex = 2).goesOnFrom(before))
        assertFalse("it still plays", before.copy(sourceLabel = "Road").goesOnFrom(before))

        val comes = before.copy(queueTrackIds = listOf("x", "s1"))
        assertFalse("another queue", comes.goesOnFrom(before))
        assertFalse("its second song, before the first one was shown", comes.copy(currentTrackId = "s1", currentIndex = 1).goesOnFrom(comes))
    }

    @Test
    fun aQueueThatArrivesBeforeItsNameKeepsItsSource() {
        val mood = PlaybackOrigin.Mood("focus")
        val pressed = PendingOriginDispatch(mood, expectedSourceLabel = "Focus", expectedQueueIds = listOf("s1", "s2"))
        val before = MediaPlaybackUiState(currentTrackId = "old", sourceLabel = "Morning", queueTrackIds = listOf("old"))
        val queue = before.copy(queueTrackIds = listOf("s1", "s2"))
        val (first, waits) = reconcilePlaybackOrigin(mood, pressed, before, queue)
        assertEquals(mood to pressed, first to waits)

        val named = queue.copy(currentTrackId = "s1", sourceLabel = "Focus")
        assertEquals(mood to null, reconcilePlaybackOrigin(first, waits, queue, named))

        var (origin, pending) = first to waits
        var now = queue
        for (songs in listOf(listOf("s1", "s2", "s3"), listOf("s1", "s3"))) {
            val edited = now.copy(queueTrackIds = songs)
            reconcilePlaybackOrigin(origin, pending, now, edited).let { origin = it.first; pending = it.second }
            assertEquals("edited to $songs", mood, origin)
            now = edited
        }
        assertEquals(mood to null, reconcilePlaybackOrigin(origin, pending, now, now.copy(sourceLabel = "Focus")))
        val replaced = now.copy(currentTrackId = "x", queueTrackIds = listOf("x"))
        assertEquals(PlaybackOrigin.UnknownExternal to null, reconcilePlaybackOrigin(origin, pending, now, replaced))
        val other = named.copy(sourceLabel = "Somebody else")
        assertEquals(PlaybackOrigin.UnknownExternal to null, reconcilePlaybackOrigin(mood, null, named, other))
    }
}
