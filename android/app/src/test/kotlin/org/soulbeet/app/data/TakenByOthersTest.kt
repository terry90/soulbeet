package org.soulbeet.app.data

import org.junit.Assert.assertEquals
import org.junit.Test

class TakenByOthersTest {
    private val taken = TakenByOthers()
    private val forgotten = mutableListOf<String>()

    private fun add(songId: String) = taken.add(songId, forgotten::add)

    @Test
    fun theLastCopiesReturnNewestFirstAndOnlyOnce() {
        val (before, _, last, first) = listOf("a", "b", "a", "a").map(::add)
        assertEquals(listOf(first, last), taken.take("a", 2))
        assertEquals(listOf(before), taken.take("a", 2))
        assertEquals(emptyList<String>(), taken.take("a", 2))
        assertEquals(1, taken.take("b", 5).size)
        assertEquals(emptyList<String>(), forgotten)
    }

    @Test
    fun theOldestIsForgottenWhenThereAreTooMany() {
        val keys = List(22) { add("song$it") }
        assertEquals(keys.take(2), forgotten)
        assertEquals(emptyList<String>(), taken.take("song1", 1))
        assertEquals(listOf(keys[2]), taken.take("song2", 1))
    }
}
