package org.soulbeet.app.ui.screens

import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.changedToDown
import androidx.compose.ui.input.pointer.changedToUp
import androidx.compose.ui.input.pointer.pointerInput
import kotlinx.coroutines.delay
import org.soulbeet.core.FfiTrack

/** How long the row that slid under the finger cannot be pressed. */
private const val SLID_MS = 500L

/** The rows that now stand where one left, or went further down, in the order of the list. */
internal fun slid(before: List<String>, now: List<String>): List<String> {
    val places = now.withIndex().associate { (place, row) -> row to place }
    val left = hashSetOf<String>()
    var next = now.size
    for (row in before.asReversed()) {
        val place = places[row]
        if (place == null || place > next) left += row
        if (place != null) next = place
    }
    var free = 0
    return before.filter { row ->
        if (row in left) free++
        (row !in left && free > 0).also { if (it) free-- }
    }
}

private class Hold(val songs: Set<String>)

/**
 * The songs of a list that slid to where another one left. The second press of a double tap on a
 * heart is not meant for them. Every other row can be pressed.
 */
@Composable
internal fun slidSongs(songs: List<FfiTrack>): Set<String> {
    val before = remember { arrayOfNulls<List<String>>(1) }
    val holds = remember { mutableStateListOf<Hold>() }
    val now = remember(songs) { songs.map { it.id } }
    val last = before[0]
    if (last !== now) {
        before[0] = now
        val moved = last?.let { slid(it, now) }.orEmpty()
        if (moved.isNotEmpty()) holds += Hold(moved.toSet())
    }
    holds.forEach { hold ->
        key(hold) {
            LaunchedEffect(Unit) {
                delay(SLID_MS)
                holds -= hold
            }
        }
    }
    return holds.flatMapTo(mutableSetOf()) { it.songs }
}

/** While it is [held], a finger works nothing in it. Keys and TalkBack do. */
@Composable
internal fun Modifier.passedOver(held: Boolean): Modifier {
    val isHeld by rememberUpdatedState(held)
    return pointerInput(Unit) {
        awaitPointerEventScope {
            while (true) {
                val event = awaitPointerEvent(PointerEventPass.Initial)
                if (isHeld) event.changes.forEach { if (it.changedToDown() || it.changedToUp()) it.consume() }
            }
        }
    }
}
