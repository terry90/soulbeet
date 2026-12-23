package org.soulbeet.app.ui.components

import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.LocalSaveableStateRegistry
import androidx.compose.runtime.saveable.SaveableStateRegistry
import androidx.compose.ui.test.junit4.createComposeRule
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ThroughTurnTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun whatIsOpenIsKeptForItsOwnPageAndNotForALaterStart() {
        val shown = mutableStateOf(false)
        var page = ""
        var start = "this start"
        var registry = SaveableStateRegistry(emptyMap()) { true }
        lateinit var open: MutableState<Boolean>
        compose.setContent {
            if (shown.value) {
                CompositionLocalProvider(LocalSaveableStateRegistry provides registry, LocalAppStart provides start) {
                    open = rememberThroughTurn(page, false)
                }
            }
        }

        fun opensWith(saved: Map<String, List<Any?>>, about: String): Boolean {
            compose.runOnIdle { shown.value = false }
            compose.runOnIdle {
                registry = SaveableStateRegistry(saved) { true }
                page = about
                shown.value = true
            }
            return compose.runOnIdle { open.value }
        }
        assertFalse(opensWith(emptyMap(), "album"))
        val saved = compose.runOnIdle {
            open.value = true
            registry.performSave()
        }
        assertTrue(opensWith(saved, "album"))
        assertFalse(opensWith(saved, "another album"))
        start = "a later start"
        assertFalse(opensWith(saved, "album"))
    }
}
