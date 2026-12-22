package org.soulbeet.app.ui.components

import androidx.compose.ui.focus.FocusRequester

/**
 * Moves the focus to the target. While it is not laid out (a row a lazy list has scrolled past, a
 * branch that is not shown, a sheet that is still opening) this does nothing and answers false,
 * where [FocusRequester.requestFocus] ends the app.
 */
internal fun FocusRequester.requestFocusIfPresent(): Boolean =
    try {
        requestFocus()
        true
    } catch (e: IllegalStateException) {
        // Compose has no way to ask beforehand. Any other fault is a real one.
        if ("FocusRequester is not initialized" !in e.message.orEmpty()) throw e
        false
    }
