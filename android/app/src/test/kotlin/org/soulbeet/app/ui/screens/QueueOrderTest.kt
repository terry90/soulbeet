package org.soulbeet.app.ui.screens

import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.queueState

class QueueOrderTest {
    private fun sections(titles: List<String>, playing: Int, endless: Set<String> = emptySet(), order: List<Int> = emptyList()) =
        queueState(titles, playing, endless, order).let { queueSections(it.effectiveQueueEntries, it.effectiveActiveDisplayIndex) }

    private val whole = sections(
        listOf("Opener", "Second", "Lantern", "Frame", "Wisteria", "Drift", "Haze"),
        playing = 2,
        endless = setOf("Drift", "Haze"),
    )

    private fun QueueSections.range(title: String) = moveRange(movable.first { it.entry.track.title == title })

    @Test
    fun songsStayOnTheirSideOfThePlayingOne() {
        assertEquals("Lantern", whole.playing?.entry?.track?.title)
        assertEquals(0..1, whole.range("Opener"))
        assertEquals(3..4, whole.range("Wisteria"))
        // An Endless song can go up among the queued ones.
        assertEquals(3..6, whole.range("Drift"))
        assertNull(sections(listOf("Lantern", "Frame"), playing = 0).range("Frame"))
    }

    @Test
    fun copiesOfASongKeepTheirOwnNames() {
        val twice = sections(listOf("Frame", "Lantern", "Frame"), playing = 1)
        assertEquals(listOf("frame#1", "lantern#1", "frame#2"), twice.order)
    }

    @Test
    fun aShuffledQueueIsReadInTheOrderItPlays() {
        val shuffled = sections(listOf("A", "B", "C", "D"), playing = 2, order = listOf(2, 3, 0, 1))
        assertEquals(listOf("D", "A", "B"), shuffled.upNext.map { it.entry.track.title })
        assertEquals(1..3, shuffled.range("A"))
    }

    @Test
    fun aDialogFollowsTheRowItWasOpenedFor() {
        val twice = sections(listOf("Lantern", "Frame", "Wisteria", "Frame"), playing = 0)
        val second = AskedSong("frame", at = 3, fromEndless = false)
        assertEquals("frame#2", second.rowIn(twice)?.key)
        // Until the player has moved it, the row is still at its old place.
        val moving = second.movedTo(3, 2)
        assertEquals(3, moving.rowIn(twice)?.at)
        val moved = sections(listOf("Lantern", "Frame", "Frame", "Wisteria"), playing = 0)
        assertEquals(2, moving.rowIn(moved)?.at)
        assertNull(moving.rowIn(sections(listOf("Lantern", "Frame", "Wisteria"), playing = 0)))
    }

    @Test
    fun aMinusRestsOnlyWhenAnotherSongPlaysAndNoneHasLeft() {
        var now = 1_000L
        val rests = QueueRests { now }
        rests.follow(playingAt = 1, count = 6)
        assertTrue("the queue has only just opened", rests.takesMinus())
        rests.follow(playingAt = 1, count = 5)
        rests.follow(playingAt = 0, count = 4)
        assertTrue("removing songs one after the other is no reason to wait", rests.takesMinus())
        rests.follow(playingAt = 1, count = 4)
        assertFalse(rests.takesMinus())
        now += 500
        assertTrue(rests.takesMinus())
    }

    @Test
    fun theSwitchRestsAfterEveryPressOnAMinus() {
        var now = 1_000L
        val rests = QueueRests { now }
        assertTrue(rests.takesSwitch())
        rests.takesMinus()
        now += 499
        assertFalse(rests.takesSwitch())
        now += 1
        assertTrue(rests.takesSwitch())
    }

    private val rows = (3..6).map { RowBounds(at = it, top = (it - 3) * 64, height = 64) }

    @Test
    fun aRowTakesThePlaceWhoseMiddleItHasPassed() {
        assertEquals(4, dropPlace(4, 3..6, middle = 96f, visible = rows))
        assertEquals(4, dropPlace(4, 3..6, middle = 159f, visible = rows))
        assertEquals(5, dropPlace(4, 3..6, middle = 161f, visible = rows))
        assertEquals(3, dropPlace(4, 3..6, middle = 31f, visible = rows))
        assertEquals(6, dropPlace(4, 3..6, middle = 900f, visible = rows))
        // The places after 5 belong to other songs.
        assertEquals(5, dropPlace(4, 3..5, middle = 900f, visible = rows))
    }

    @Test
    fun aRowThatScrolledAwayCountsWhatItPassed() {
        val further = (20..23).map { RowBounds(at = it, top = (it - 20) * 64, height = 64) }
        assertEquals(19, dropPlace(4, 3..40, middle = 10f, visible = further))
        assertEquals(21, dropPlace(4, 3..40, middle = 100f, visible = further))
        assertEquals(24, dropPlace(38, 3..40, middle = 250f, visible = further))
        assertEquals(22, dropPlace(38, 3..40, middle = 150f, visible = further))
    }

    private fun fit(room: Int, count: Int = 70, number: Int = 27, save: Int = 88, clear: Int = 90, edit: Int = 58) =
        ToolbarFit(room.dp, count.dp, number.dp, save.dp, clear.dp, edit.dp)

    @Test
    fun wordsOfTheToolbarGiveWayInTurn() {
        assertTrue(fit(288).run { namesSave && namesSongs && gapToDone == 12.dp })
        assertFalse(fit(265).namesSave)
        assertTrue(fit(242).namesSongs)
        // First the gap before Done, then the word after the number.
        assertTrue(fit(239).run { namesSongs && gapToDone == 8.dp })
        assertTrue(fit(230).run { !namesSongs && gapToDone == 12.dp && !wraps })
        assertTrue(fit(196).run { gapToDone == 8.dp && !wraps })
        assertTrue(fit(180).wraps)
        // Saving as an icon needs more room than a short Clear up next.
        assertTrue(fit(170, clear = 40).wraps)
    }
}
