package org.soulbeet.app.ui.components

import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class FocusTest {
    @Test
    fun noPlaceAsksForTheFocusInAWayThatCanEndTheApp() {
        val bare = java.io.File("src/main/kotlin").walk()
            .filter { it.extension == "kt" && it.name != "Focus.kt" }
            .flatMap { file -> file.readLines().filter { ".requestFocus()" in it }.map { "${file.name}: ${it.trim()}" } }
            .toList()
        assertTrue(bare.joinToString("\n"), bare.isEmpty())
    }

    @get:Rule val compose = createComposeRule()

    @Test
    fun aRowThatIsScrolledAwayIsLeftAloneAndTakesTheFocusOnceItIsBack() {
        val focus = FocusRequester()
        val list = LazyListState()
        compose.setContent {
            LazyColumn(Modifier.height(100.dp), list) {
                items(50) {
                    Box(Modifier.size(50.dp).testTag("$it").then(if (it == 0) Modifier.focusRequester(focus) else Modifier).focusable())
                }
            }
        }

        compose.runOnIdle { runBlocking { list.scrollToItem(40) } }
        compose.runOnIdle {
            assertThrows(IllegalStateException::class.java) { focus.requestFocus() }
            assertFalse(focus.requestFocusIfPresent())
        }

        compose.runOnIdle { runBlocking { list.scrollToItem(0) } }
        compose.runOnIdle { assertTrue(focus.requestFocusIfPresent()) }
        compose.onNodeWithTag("0").assertIsFocused()
    }

    @Test
    fun aRequesterThatCanNeverHaveATargetIsAFault() {
        assertThrows(IllegalStateException::class.java) { FocusRequester.Default.requestFocusIfPresent() }
    }
}
