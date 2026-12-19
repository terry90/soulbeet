package org.soulbeet.app.ui

import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshState
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.LibraryRefreshBox

@OptIn(ExperimentalMaterial3Api::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp")
class LibraryRefreshBoxTest {
    @get:Rule val compose = createComposeRule()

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
