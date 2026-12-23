package org.soulbeet.app.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.currentCompositeKeyHash
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.staticCompositionLocalOf

/** Made with the view model, which knows the open pages and ends with the app. */
val LocalAppStart = staticCompositionLocalOf { "" }

/**
 * Keeps the open menu or question of the page of [about] when the phone is turned. It never comes up by
 * itself after the app was ended. A name that is typed goes by `rememberSaveable` with a key of its own.
 */
@Composable
internal fun <T> rememberThroughTurn(about: String, initial: T): MutableState<T> =
    rememberSaveable(about, key = "${LocalAppStart.current} $about $currentCompositeKeyHash") { mutableStateOf(initial) }
