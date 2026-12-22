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
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferSection

// Rows go, come and change while a finger is on its way to them. What it hits then is not what it
// was meant for.

/** How long what moved cannot be pressed. */
private const val HOLD_MS = 500L

/** What a press can hit. */
internal sealed interface Spot {
    /** With the button beside it. */
    data class Heading(val section: FfiTransferSection) : Spot
    data class Row(val groupId: String) : Spot
    data class Song(val item: String) : Spot
}

/** How a spot stands in the list. */
private data class Stand(
    val spot: Spot,
    /** The album it is a song of. It is there while that is open. */
    val album: String? = null,
    val main: FfiTransferAction? = null,
    val canStop: Boolean = false,
    val hasMenu: Boolean = false,
    /** Whether a line under it says how the last request went. */
    val hasLine: Boolean = false,
) {
    /** What a press on it does, wherever it is. */
    val does get() = Triple(main, canStop, hasMenu)
}

/** The list from the top down. [hasLine] is asked of each card and of each of its songs. */
private fun stands(
    groups: List<FfiTransferGroup>,
    hasLine: (FfiTransferGroup, FfiTransferItem?) -> Boolean,
): List<Stand> = FfiTransferSection.entries.flatMap { section ->
    val rows = groups.filter { it.section == section }
    if (rows.isEmpty()) return@flatMap emptyList()
    listOf(Stand(Spot.Heading(section))) + rows.flatMap { group ->
        val row = Stand(
            spot = Spot.Row(group.groupId),
            main = group.main,
            canStop = group.items.any { it.canCancel },
            hasMenu = group.menu.isNotEmpty(),
            hasLine = hasLine(group, null),
        )
        val songs = if (group.isAlbum) group.items else emptyList()
        listOf(row) + songs.map {
            Stand(
                spot = Spot.Song(it.item),
                album = group.groupId,
                canStop = it.canCancel,
                hasMenu = it.menu.isNotEmpty(),
                hasLine = hasLine(group, it),
            )
        }
    }
}

/** What stands elsewhere than before, or does something else where it is. */
private fun movedSince(before: List<Stand>, now: List<Stand>, open: Set<String>): Set<Spot> {
    fun shown(stands: List<Stand>) = stands.filter { it.album == null || it.album in open }
    val had = shown(before)
    var isBelow = false
    return buildSet {
        shown(now).forEachIndexed { nth, stand ->
            val same = had.getOrNull(nth)?.takeIf { it.spot == stand.spot }
            // A button can stand on a line of its own.
            if (same == null || (same.main == null) != (stand.main == null)) isBelow = true
            if (isBelow || same?.does != stand.does) add(stand.spot)
            if (same != null && same.hasLine != stand.hasLine) isBelow = true
        }
    }
}

private class Hold(val spots: Set<Spot>)

/**
 * The spots that cannot be pressed for now, since they moved. Progress and the words of a row move
 * nothing.
 */
@Composable
internal fun heldSpots(
    groups: List<FfiTransferGroup>,
    open: Set<String>,
    hasLine: (FfiTransferGroup, FfiTransferItem?) -> Boolean,
): Set<Spot> {
    val before = remember { arrayOfNulls<List<Stand>>(1) }
    val holds = remember { mutableStateListOf<Hold>() }
    val now = stands(groups, hasLine)
    val moved = before[0]?.let { movedSince(it, now, open) }
    before[0] = now
    if (!moved.isNullOrEmpty()) holds += Hold(moved)
    holds.forEach { hold ->
        key(hold) {
            LaunchedEffect(Unit) {
                delay(HOLD_MS)
                holds -= hold
            }
        }
    }
    return holds.flatMapTo(mutableSetOf()) { it.spots }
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

/**
 * The entries of an open menu: those it was [opened] with, in their places, each with whether it is
 * [offered] still. Like `open_menu` of the other clients.
 */
internal fun openMenu(
    opened: List<FfiTransferAction>,
    offered: List<FfiTransferAction>,
): List<Pair<FfiTransferAction, Boolean>> = opened.map { it to (it in offered) }
