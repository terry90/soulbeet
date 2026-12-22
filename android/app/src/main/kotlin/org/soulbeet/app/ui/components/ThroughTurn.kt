package org.soulbeet.app.ui.components

import androidx.compose.runtime.Composable
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.currentCompositeKeyHash
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import java.util.UUID

/** The page of [about] ends with the app, so a later start must not find what was open on it. */
internal val ThisStart = UUID.randomUUID().toString()

/** Keeps what is open or typed on the page of [about] when the phone is turned. */
@Composable
internal fun <T> rememberThroughTurn(about: String, initial: T): MutableState<T> =
    rememberSaveable(about, key = "$ThisStart $about $currentCompositeKeyHash") { mutableStateOf(initial) }
