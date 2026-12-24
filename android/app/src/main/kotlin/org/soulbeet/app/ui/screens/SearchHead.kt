package org.soulbeet.app.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Cast
import androidx.compose.material.icons.filled.CastConnected
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.AppTab
import org.soulbeet.app.R
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.DotsMenu
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.SoulbeetPixelLogo
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.components.tabIcon
import org.soulbeet.media.R as MediaR

/** The top of Search is one line: logo, field and [more]. */
@Composable
internal fun SearchTopBar(
    query: String,
    offlineOnly: Boolean,
    busy: Boolean,
    onQueryChange: (String) -> Unit,
    onSubmit: (String) -> Unit,
    /** The field got the focus or lost it. */
    onTyping: (Boolean) -> Unit = {},
    more: @Composable () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    Column(
        Modifier
            .fillMaxWidth()
            .background(colors.canvas)
            .statusBarsPadding(),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
                .heightIn(min = 56.dp)
                .padding(start = 16.dp),
        ) {
            // One of its 16 columns is empty, so the beet itself stands on the margin.
            SoulbeetPixelLogo(size = 26.dp, modifier = Modifier.offset(x = -(26.dp / 16)))
            Spacer(Modifier.width(12.dp))
            SearchField(query, offlineOnly, busy, onQueryChange, onSubmit, onTyping, Modifier.weight(1f))
            Spacer(Modifier.width(4.dp))
            more()
        }
    }
}

@Composable
private fun SearchField(
    query: String,
    offlineOnly: Boolean,
    busy: Boolean,
    onQueryChange: (String) -> Unit,
    onSubmit: (String) -> Unit,
    onTyping: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val focusManager = LocalFocusManager.current
    val focus = remember { FocusRequester() }
    var typing by remember { mutableStateOf(false) }
    val name = stringResource(
        if (offlineOnly) R.string.search_placeholder_offline else R.string.search_bar_aria,
    )
    BasicTextField(
        value = query,
        onValueChange = onQueryChange,
        singleLine = true,
        textStyle = type.body.copy(color = colors.textPrimary),
        cursorBrush = SolidColor(colors.leafSolid),
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(
            onSearch = {
                focusManager.clearFocus()
                onSubmit(query)
            },
        ),
        modifier = modifier
            .focusRequester(focus)
            .onFocusChanged {
                typing = it.isFocused
                onTyping(typing)
            }
            .semantics { contentDescription = name },
        decorationBox = { text ->
            // 44 is seen of a target of 48.
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .padding(vertical = 2.dp)
                    .background(if (typing) colors.surfaceHigh else colors.surface, SoulbeetShapes.md)
                    .border(1.dp, if (typing) colors.leafSolid else colors.borderDefault, SoulbeetShapes.md)
                    .heightIn(min = 44.dp)
                    .padding(start = 12.dp),
            ) {
                Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) {
                    if (busy) {
                        CircularProgressIndicator(
                            color = colors.leafSolid,
                            strokeWidth = 2.dp,
                            modifier = Modifier.size(18.dp),
                        )
                    } else {
                        Icon(
                            imageVector = AppTab.SEARCH.tabIcon(),
                            contentDescription = null,
                            tint = colors.textMuted,
                            modifier = Modifier.size(20.dp),
                        )
                    }
                }
                Spacer(Modifier.width(10.dp))
                Box(Modifier.weight(1f)) {
                    if (query.isEmpty()) {
                        Text(
                            text = name,
                            style = type.body,
                            color = colors.textMuted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.clearAndSetSemantics {},
                        )
                    }
                    text()
                }
                // Its place is kept, so the text never gets shorter when it comes.
                Box(Modifier.width(48.dp).height(44.dp)) {
                    if (query.isNotEmpty()) {
                        IconButton(
                            onClick = {
                                onQueryChange("")
                                focus.requestFocusIfPresent()
                            },
                            modifier = Modifier.align(Alignment.Center).size(48.dp),
                        ) {
                            Icon(
                                imageVector = Icons.Filled.Close,
                                contentDescription = stringResource(R.string.android_search_clear_cd),
                                tint = colors.textSecondary,
                                modifier = Modifier.size(18.dp),
                            )
                        }
                    }
                }
            }
        },
    )
}

/** What stands as buttons at the top of the other tabs, behind the dots of Search. */
@Composable
internal fun SearchMore(
    offline: OfflineShown,
    unreadNotifications: Int,
    activeTransfers: Int,
    needsAttentionTransfers: Int,
    showConnectAction: Boolean,
    isRemoteControlling: Boolean,
    onDirectSearch: () -> Unit,
    onOpenConnect: () -> Unit,
    onOpenNotifications: () -> Unit,
    onOpenTransfers: () -> Unit,
    onGoOnline: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val more = stringResource(R.string.nav_more)
    val attention = needsAttentionTransfers.takeIf { it > 0 }?.let {
        stringResource(R.string.android_app_transfers_attention_cd, it.toString())
    }
    val unread = unreadNotifications.takeIf { it > 0 }?.let {
        stringResource(R.string.android_topbar_notifications_unread_cd, it)
    }
    val waiting = needsAttentionTransfers + unreadNotifications
    val transfers = needsAttentionTransfers + activeTransfers
    Box {
        DotsMenu(
            label = when {
                attention != null && unread != null -> stringResource(R.string.nav_more_waiting_both, attention, unread)
                else -> (attention ?: unread)?.let { stringResource(R.string.nav_more_waiting, it) } ?: more
            },
            title = more,
            // The dots end on the page margin, their button at the edge of the page.
            dotsToEnd = 16.dp,
        ) {
            MenuEntry(
                icon = Icons.Filled.Tune,
                label = stringResource(R.string.search_direct_search),
                onClick = onDirectSearch,
                enabled = offline == OfflineShown.ONLINE,
            )
            MenuEntry(
                icon = Icons.Filled.CloudDownload,
                label = stringResource(R.string.android_transfers_title),
                onClick = onOpenTransfers,
                count = transfers.takeIf { it > 0 }?.toString(),
            )
            MenuEntry(
                icon = Icons.Rounded.NotificationsNone,
                label = stringResource(R.string.android_topbar_notifications_cd),
                onClick = onOpenNotifications,
                count = unreadNotifications.takeIf { it > 0 }?.toString(),
            )
            if (showConnectAction) {
                MenuEntry(
                    icon = if (isRemoteControlling) Icons.Filled.CastConnected else Icons.Filled.Cast,
                    label = stringResource(R.string.android_player_devices),
                    onClick = onOpenConnect,
                )
            }
            if (offline != OfflineShown.ONLINE) {
                MenuEntry(
                    icon = Icons.Filled.CloudOff,
                    label = stringResource(MediaR.string.player_go_online),
                    onClick = onGoOnline,
                    enabled = offline == OfflineShown.ON,
                )
            }
            MenuEntry(Icons.Filled.Settings, stringResource(R.string.android_topbar_settings_cd), onOpenSettings)
        }
        if (waiting > 0) {
            // Gold waits for the listener, the accent is only news.
            val decides = needsAttentionTransfers > 0
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(end = 5.dp)
                    .heightIn(min = 16.dp)
                    .widthIn(min = 16.dp)
                    .background(if (decides) colors.gold else colors.accentSolid, SoulbeetShapes.full)
                    .padding(horizontal = 4.dp, vertical = 1.dp)
                    .clearAndSetSemantics {},
            ) {
                // The menu names the counts in the size of the listener. Here they would cover the dots.
                val (size, line) = with(LocalDensity.current) { 9.dp.toSp() to 11.dp.toSp() }
                Text(
                    text = if (waiting > 9) "9+" else "$waiting",
                    style = type.monoXs.copy(fontSize = size, lineHeight = line),
                    color = if (decides) colors.sunken else colors.textPrimary,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}
