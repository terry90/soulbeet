package org.soulbeet.app.ui

import org.junit.Assert.assertEquals
import org.junit.Test
import org.soulbeet.app.ui.screens.slid

class SlidSongsTest {
    @Test
    fun onlyTheRowsThatTookAPlaceWaitForAMoment() {
        fun moved(now: String) = slid(listOf("a", "b", "c", "d"), now.map { it.toString() }).joinToString("")
        assertEquals("b", moved("bcd"))
        assertEquals("d", moved("abd"))
        assertEquals("two places are free", "cd", moved("cd"))
        assertEquals("the last one leaves no place", "", moved("abc"))
        assertEquals("a new song on top is no row that slid", "", moved("nabcd"))
        assertEquals("", moved("abcd"))
        assertEquals("", moved(""))
        assertEquals("one that goes further down leaves its place, too", "c", moved("acdb"))
        assertEquals("d", moved("abdnc"))
    }
}
