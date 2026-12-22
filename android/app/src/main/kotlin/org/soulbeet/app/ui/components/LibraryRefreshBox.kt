package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshState
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography

/** @param waiting the list is being asked something else. A pull stays down and refreshes then. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun LibraryRefreshBox(
    isRefreshing: Boolean,
    libraryOpenFailed: Boolean,
    onRefresh: () -> Unit,
    modifier: Modifier = Modifier,
    waiting: Boolean = false,
    errorBottomPadding: Dp = 24.dp,
    pullState: PullToRefreshState = rememberPullToRefreshState(),
    content: @Composable () -> Unit,
) {
    // Material 3 needs to observe a refresh even when the request finishes in the same frame.
    var requested by remember { mutableStateOf(false) }
    LaunchedEffect(requested, waiting) {
        if (requested && !waiting) {
            onRefresh()
            requested = false
        }
    }
    PullToRefreshBox(
        state = pullState,
        isRefreshing = requested || isRefreshing,
        onRefresh = { requested = true },
        modifier = modifier.fillMaxSize(),
    ) {
        if (libraryOpenFailed) {
            val colors = LocalSoulbeetColors.current
            val type = LocalSoulbeetTypography.current
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(start = 24.dp, end = 24.dp, top = 24.dp, bottom = errorBottomPadding),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
            ) {
                Text(
                    text = stringResource(R.string.android_library_open_failed),
                    style = type.body,
                    color = colors.textPrimary,
                    textAlign = TextAlign.Center,
                )
                TextButton(
                    onClick = onRefresh,
                    enabled = !isRefreshing,
                    modifier = Modifier.heightIn(min = 48.dp),
                ) {
                    Text(stringResource(R.string.modal_retry), color = colors.leafText)
                }
            }
        } else {
            content()
        }
    }
}
