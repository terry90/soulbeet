package org.soulbeet.app.ui.screens

import androidx.activity.compose.BackHandler
import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Folder
import androidx.compose.material.icons.outlined.MusicNote
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.state.ToggleableState
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.soulbeet.app.DirectSearchUi
import org.soulbeet.app.R
import org.soulbeet.app.SourcePickUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.NoticeCard
import org.soulbeet.app.ui.components.NoticeLink
import org.soulbeet.app.ui.components.Segment
import org.soulbeet.app.ui.components.Segments
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.core.FfiDirectScope
import org.soulbeet.core.FfiDirectService
import org.soulbeet.media.R as MediaR

internal class DirectSearchActions(
    val onSearch: () -> Unit,
    val onScope: (FfiDirectScope) -> Unit,
    val onService: (String) -> Unit,
    val onViewTransfers: () -> Unit,
    val onGoOnline: () -> Unit,
    val onBack: () -> Unit,
)

/** Looks for files by a text in the services, without the catalog. The field for it is in [SearchTopBar]. */
@Composable
internal fun DirectSearchPage(
    direct: DirectSearchUi,
    /** What was found, or null before anything was searched for. */
    shown: SourcePickUi?,
    /** Why nothing can be searched for or sent now. */
    @StringRes held: Int?,
    offlineOnly: Boolean,
    /** The listener can switch services on. */
    isAdmin: Boolean,
    actions: DirectSearchActions,
    /** How far the player and the tabs stand in front of the page. */
    pageEnd: Dp,
    /** Nothing else is open in front of it. */
    takesBack: Boolean,
    onBarHeight: (Dp) -> Unit,
    /** What led here is gone, so the card of the page takes its focus. */
    takesFocus: Boolean = false,
    isTyping: () -> Boolean = { false },
) {
    BackHandler(enabled = takesBack, onBack = actions.onBack)
    val start = remember { FocusRequester() }
    var isNew by rememberSaveable { mutableStateOf(takesFocus) }
    val hasCard = offlineOnly || direct.isSettled
    LaunchedEffect(hasCard) {
        if (!isNew || !hasCard) return@LaunchedEffect
        // It is there once the page is laid out.
        withFrameNanos {}
        start.requestFocusIfPresent()
        isNew = false
    }
    val isSearching = shown?.view?.searching == true
    val frame = PickFrame(
        title = null,
        side = 16.dp,
        pageEnd = pageEnd,
        takesBack = takesBack,
        isTyping = isTyping,
        controls = { filters ->
            Controls(direct, isSearching, canSearch = held == null && !direct.hasNoServices, actions, filters)
        },
        idle = { Idle(direct, held, offlineOnly, isAdmin, start, actions.onGoOnline) },
        onBarHeight = onBarHeight,
        isAdmin = isAdmin,
    )
    PickPage(shown.takeIf { direct.isSettled && !direct.hasNoServices }, frame, held, actions.onViewTransfers, actions.onBack)
}

/** Before a search the page says what to do, or why it cannot search. */
@Composable
private fun Idle(
    direct: DirectSearchUi,
    @StringRes held: Int?,
    offlineOnly: Boolean,
    isAdmin: Boolean,
    focus: FocusRequester,
    onGoOnline: () -> Unit,
) = when {
    offlineOnly -> NoticeCard(
        title = stringResource(R.string.modal_offline_only),
        detail = stringResource(R.string.modal_offline_refused),
        focus = focus,
        links = listOf(NoticeLink(stringResource(MediaR.string.player_go_online), onClick = onGoOnline)),
    )
    direct.hasNoServices -> NoticeCard(
        title = stringResource(R.string.search_no_source_on),
        detail = stringResource(if (isAdmin) R.string.search_no_source_on_admin else R.string.search_no_source_on_detail),
        focus = focus,
    )
    direct.isSettled -> NoticeCard(
        title = stringResource(R.string.search_direct_empty_title),
        detail = stringResource(
            if (direct.words.isBlank()) R.string.search_direct_empty_body else R.string.search_sources_ready_body,
        ),
        focus = focus,
        held = held?.let { stringResource(it) },
    )
    else -> Unit
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Controls(
    direct: DirectSearchUi,
    isSearching: Boolean,
    canSearch: Boolean,
    actions: DirectSearchActions,
    filters: @Composable (Dp) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val services = direct.services.orEmpty()
    Column(
        verticalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier.padding(start = 16.dp, top = 12.dp, end = 16.dp, bottom = 20.dp),
    ) {
        Scopes(direct.scope, actions.onScope)
        if (services.isNotEmpty()) {
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                services.forEach { ServiceBox(it, direct.isTicked(it), onToggle = { actions.onService(it.id) }) }
            }
        }
        if (services.any { it.isSlow }) {
            Text(stringResource(R.string.search_dc_rate_note), style = pickText(12, 18f), color = colors.textMuted)
        }
        if (direct.hasNoneTicked) {
            Text(
                text = stringResource(R.string.search_select_one_source),
                style = pickText(13, 20f),
                color = colors.crimsonText,
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Assertive },
            )
        }
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            // What the words of the button leave.
            val room = maxWidth - measured(stringResource(R.string.search_sources_btn), ButtonText()) - 78.dp
            Row(horizontalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxWidth()) {
                SearchButton(
                    isSearching = isSearching,
                    isEnabled = canSearch && direct.words.isNotBlank(),
                    onClick = actions.onSearch,
                    modifier = Modifier.weight(1f, fill = false),
                )
                filters(room)
            }
        }
    }
}

@Composable
private fun ButtonText() = pickText(15, 20f, FontWeight.SemiBold)

@Composable
private fun SearchButton(isSearching: Boolean, isEnabled: Boolean, onClick: () -> Unit, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    val busy = stringResource(R.string.android_common_loading)
    val focusManager = LocalFocusManager.current
    Button(
        // It keeps the focus while it searches.
        onClick = {
            if (isEnabled) {
                focusManager.clearFocus()
                onClick()
            }
        },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(containerColor = colors.leafSolid, contentColor = colors.leafInk),
        contentPadding = PaddingValues(horizontal = 20.dp),
        modifier = modifier
            .heightIn(min = 48.dp)
            .alpha(if (isEnabled) 1f else 0.5f)
            .semantics {
                if (isSearching) stateDescription = busy
                if (!isEnabled) disabled()
            },
    ) {
        Box(Modifier.size(18.dp), contentAlignment = Alignment.Center) {
            if (isSearching) {
                CircularProgressIndicator(Modifier.size(16.dp), colors.leafInk, strokeWidth = 2.dp)
            } else {
                Icon(Icons.Outlined.Search, contentDescription = null, Modifier.size(18.dp))
            }
        }
        Spacer(Modifier.width(8.dp))
        Text(stringResource(R.string.search_sources_btn), style = ButtonText())
    }
}

@Composable
private fun Scopes(chosen: FfiDirectScope, onChoose: (FfiDirectScope) -> Unit) {
    Segments(
        listOf(
            Triple(FfiDirectScope.FOLDERS, R.string.search_scope_folders, Icons.Outlined.Folder),
            Triple(FfiDirectScope.FILES, R.string.search_scope_files, Icons.Outlined.MusicNote),
        ).map { (scope, word, icon) -> Segment(stringResource(word), scope == chosen, icon) { onChoose(scope) } },
    )
}

@Composable
private fun ServiceBox(service: FfiDirectService, isTicked: Boolean, onToggle: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Surface(
        shape = RoundedCornerShape(10.dp),
        color = colors.surfaceLow,
        border = BorderStroke(1.dp, colors.borderSubtle),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier
                .toggleable(isTicked, role = Role.Checkbox, onValueChange = { onToggle() })
                .heightIn(min = 48.dp)
                .padding(horizontal = 12.dp),
        ) {
            TickBox(if (isTicked) ToggleableState.On else ToggleableState.Off, isLocked = false)
            Text(
                text = service.name,
                style = pickText(14, 20f, FontWeight.Medium),
                color = if (isTicked) colors.textPrimary else colors.textSecondary,
            )
        }
    }
}
