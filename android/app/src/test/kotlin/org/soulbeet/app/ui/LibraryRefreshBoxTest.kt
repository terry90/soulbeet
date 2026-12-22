package org.soulbeet.app.ui

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshState
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.LibraryRefreshBox
import org.soulbeet.app.ui.components.tabListPadding

@OptIn(ExperimentalMaterial3Api::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp")
class LibraryRefreshBoxTest {
    @get:Rule val compose = createComposeRule()

    @Test
    fun lastRowAndRetryClearTheFloatingPlayer() {
        val inset = PaddingValues(bottom = 96.dp).tabListPadding().calculateBottomPadding()
        assertEquals(110.dp, inset)
        assertEquals(24.dp, PaddingValues(0.dp).tabListPadding().calculateBottomPadding())
        compose.setContent {
            SoulbeetTheme {
                LibraryRefreshBox(
                    isRefreshing = false,
                    libraryOpenFailed = true,
                    onRefresh = {},
                    modifier = Modifier.height(240.dp).testTag("library"),
                    errorBottomPadding = inset,
                ) {}
            }
        }
        val viewport = compose.onNodeWithTag("library").fetchSemanticsNode().boundsInRoot
        val retry = compose.onNodeWithText("Retry").fetchSemanticsNode().boundsInRoot
        val clearance = with(compose.density) { inset.roundToPx() }
        assertTrue(viewport.bottom - retry.bottom >= clearance)
    }

    @Test
    fun aPullWaitsForTheSearchUnderWay() {
        var requests = 0
        val searching = mutableStateOf(true)
        compose.setContent {
            SoulbeetTheme {
                LibraryRefreshBox(
                    isRefreshing = false,
                    libraryOpenFailed = false,
                    onRefresh = { requests++ },
                    waiting = searching.value,
                ) { LazyColumn(Modifier.fillMaxSize()) { item { Text("Saved track") } } }
            }
        }
        compose.onRoot().performTouchInput { swipeDown() }
        compose.runOnIdle { assertEquals(0, requests) }
        searching.value = false
        compose.runOnIdle { assertEquals(1, requests) }
        searching.value = true
        searching.value = false
        compose.runOnIdle { assertEquals("one pull, one refresh", 1, requests) }
    }

    @Test
    fun immediateFailureHidesTheRefreshArrowAndRetryRestoresContent() {
        var requests = 0
        val failed = mutableStateOf(true)
        lateinit var pull: PullToRefreshState
        compose.setContent {
            SoulbeetTheme {
                pull = rememberPullToRefreshState()
                LibraryRefreshBox(
                    isRefreshing = false,
                    libraryOpenFailed = failed.value,
                    onRefresh = { failed.value = ++requests < 2 },
                    pullState = pull,
                ) { Text("Saved track") }
            }
        }
        compose.onNodeWithText("Saved track").assertDoesNotExist()
        compose.onRoot().performTouchInput { swipeDown() }
        compose.runOnIdle {
            assertEquals(1, requests)
            assertEquals(0f, pull.distanceFraction, 0.001f)
        }
        compose.onNodeWithText("Retry").performClick()
        compose.onNodeWithText("Saved track").assertExists()
    }
}
