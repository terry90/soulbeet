package org.soulbeet.app.data

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

enum class FolderCheck {
    CHECKING,

    /** The question failed, which says nothing about the folder. */
    UNKNOWN,
    MISSING,
    READY,
}

/**
 * Whether the server has a folder to download to. [hasFolder] answers null when the server could not be
 * asked.
 */
internal class FolderAnswer(
    private val scope: CoroutineScope,
    private val hasFolder: suspend () -> Boolean?,
) {
    private val known = MutableStateFlow(FolderCheck.CHECKING)
    private var turn = 0

    val check: StateFlow<FolderCheck> = known.asStateFlow()

    /** What is known stays until the server has answered, so nothing flickers on the way back to Search. */
    fun ask() {
        val mine = ++turn
        if (known.value == FolderCheck.UNKNOWN) known.value = FolderCheck.CHECKING
        scope.launch {
            val answer = hasFolder()
            // An older answer never replaces a newer one.
            if (mine != turn) return@launch
            known.value = when (answer) {
                true -> FolderCheck.READY
                false -> FolderCheck.MISSING
                null -> known.value.takeIf { it != FolderCheck.CHECKING } ?: FolderCheck.UNKNOWN
            }
        }
    }

    /** The folder of one server says nothing about another. */
    fun forget() {
        turn++
        known.value = FolderCheck.CHECKING
    }
}
