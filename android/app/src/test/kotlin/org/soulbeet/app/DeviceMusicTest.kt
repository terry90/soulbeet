package org.soulbeet.app

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.core.FfiConnectRepeatMode
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.media.MediaPlaybackUiState

class DeviceMusicTest {
    private val songs = listOf("song-1", "song-2", "song-3", "more-1")

    /** Four songs, the last one from Endless, in the middle of the first. */
    private val before = buildPlaybackSnapshotFromState(
        MediaPlaybackUiState(currentTrackId = "song-1", queueTrackIds = songs, isPlaying = true, durationMs = 180_000L),
        10_000L, emptyList(), 1f, false, false, FfiConnectRepeatMode.OFF, nowMs = 1_000_000L, endless = true,
    ).copy(queueEndless = listOf(false, false, false, true))

    /** Ten seconds later. */
    private val after = before.copy(positionMs = 20_000uL, updatedAtMs = before.updatedAtMs + 10_000L)

    private fun FfiPlaybackSnapshot.queue(vararg ids: String, endless: List<Boolean> = ids.map { it.startsWith("more") }) =
        copy(queueSongIds = ids.toList(), queueEndless = endless)

    @Test
    fun musicThatGoesOnByItselfWasNotChosenOnTheDevice() {
        assertFalse(after.chosenSince(before))
        assertFalse(after.copy(isPlaying = false).chosenSince(before))

        val next = after.copy(songId = "song-2", queueIndex = 1u, positionMs = 0uL, isPlaying = false, updatedAtMs = before.updatedAtMs + 170_000L)
        assertFalse(next.chosenSince(before))
        assertFalse(next.queue("song-1", "song-2", "song-3", "more-2", "more-3").chosenSince(before))
        assertFalse(next.queue("song-1", "song-2", "song-3", "more-2", "more-3", endless = emptyList()).chosenSince(before))
        assertFalse(after.copy(shuffle = true).queue("song-1", "song-3", "song-2", "more-1").chosenSince(before))
    }

    @Test
    fun aLongQueueIsReportedInPartsThatMoveWithTheSong() {
        fun part(start: Int, song: Int) = before.copy(
            songId = "song-$song",
            queueSongIds = (start until start + 500).map { "song-$it" },
            queueEndless = List(500) { false },
            queueWindowStart = start.toUInt(),
            queueIndex = (song - start).toUInt(),
        )
        val first = part(50, 300)
        val second = part(51, 301).copy(updatedAtMs = first.updatedAtMs + 170_000L)
        assertFalse(second.chosenSince(first))
        val added = second.copy(queueSongIds = second.queueSongIds.toMutableList().apply { add(251, "added"); removeAt(500) })
        assertTrue(added.chosenSince(first))
    }

    @Test
    fun musicSomebodyStartsOnTheDeviceWasChosen() {
        assertTrue("Next in the middle of a song", after.copy(songId = "song-2").chosenSince(before))
        assertTrue(after.copy(songId = "other-1").queue("other-1", "other-2").chosenSince(before))
        assertTrue(after.queue("song-1", "added", "song-2", "song-3", "more-1").chosenSince(before))
        assertTrue(after.queue("song-1", "song-2", "song-3", "added", "more-1").chosenSince(before))
        assertTrue(after.queue("song-1", "song-3", "song-2", "more-1").chosenSince(before))
        assertTrue(after.queue("song-1", "song-2", "more-1").chosenSince(before))
        assertTrue(after.copy(songId = null).queue().chosenSince(before))
        assertTrue(after.chosenSince(before.copy(songId = null, isPlaying = false).queue()))
    }

    @Test
    fun theAnswerToAPressFromHereIsNotSomebodyElse() {
        val music = DeviceMusic()
        fun report(device: String, song: String, at: Long) = music.report(device, before.copy(songId = song), at)
        assertFalse(report("kitchen", "song-1", 0L))
        assertTrue(report("kitchen", "song-3", 1_000L))

        music.chosenFromHere(2_000L)
        assertFalse(report("kitchen", "song-3", 2_100L))
        assertFalse(report("kitchen", "more-1", 6_000L))
        assertFalse(report("kitchen", "song-1", 6_500L))
        assertTrue(report("kitchen", "song-2", 7_500L))

        music.chosenFromHere(8_000L)
        assertTrue(report("kitchen", "song-1", 23_000L))

        assertFalse(report("study", "song-3", 24_000L))
        assertFalse(music.report("study", null, 25_000L))
        assertTrue(report("study", "song-3", 26_000L))
    }
}
