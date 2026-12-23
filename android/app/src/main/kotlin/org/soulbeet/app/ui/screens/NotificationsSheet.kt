package org.soulbeet.app.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.WarningAmber
import androidx.compose.material.icons.rounded.NotificationsNone
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.Inbox
import org.soulbeet.app.InboxList
import org.soulbeet.app.InboxRow
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ArtworkFallbackKind
import org.soulbeet.app.ui.components.DotsMenu
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.ListHint
import org.soulbeet.app.ui.components.ListMessage
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.SheetContent
import org.soulbeet.app.ui.components.TrackArtwork
import org.soulbeet.app.ui.components.WholeLines
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.shareAge
import org.soulbeet.app.ui.shareWords
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.media.R as MediaR

internal class NotificationActions(
    val close: () -> Unit,
    val markAllRead: () -> Unit,
    /** Whatever the header or the list says failed. */
    val retry: () -> Unit,
    val open: (FfiUserNotification) -> Unit,
    val dismiss: (String) -> Unit,
    val goOnline: () -> Unit,
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun NotificationsSheet(
    inbox: Inbox,
    offlineOnly: Boolean,
    artAuthority: String,
    notice: UiNotice?,
    onDismissNotice: () -> Unit,
    actions: NotificationActions,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val closeFocus = remember { FocusRequester() }
    val window = LocalConfiguration.current.run { screenWidthDp to screenHeightDp }
    // The sheet stands on its lower edge, so its header would move with every row that goes.
    var tallest by remember(window) { mutableIntStateOf(0) }

    ModalBottomSheet(
        onDismissRequest = actions.close,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        SheetContent(
            Modifier
                .heightIn(min = with(LocalDensity.current) { tallest.toDp() })
                .onSizeChanged { tallest = maxOf(tallest, it.height) },
        ) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(start = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = stringResource(R.string.android_topbar_notifications_cd),
                    style = type.titleMd,
                    color = colors.textPrimary,
                    maxLines = 1,
                    modifier = Modifier.semantics { heading() },
                )
                InboxStatus(
                    header = inbox.header,
                    onMarkAllRead = actions.markAllRead,
                    onRetry = actions.retry,
                    thenFocus = closeFocus,
                    modifier = Modifier.weight(1f).padding(start = 12.dp),
                )
                // The cross, not its target, ends where the dots of the rows do.
                IconButton(
                    onClick = actions.close,
                    modifier = Modifier.offset(x = 1.dp).size(48.dp).focusRequester(closeFocus),
                ) {
                    Icon(
                        imageVector = Icons.Filled.Close,
                        contentDescription = stringResource(R.string.android_common_close),
                        tint = colors.textSecondary,
                    )
                }
            }
            HorizontalDivider(color = colors.borderSubtle)
            if (inbox.list == InboxList.ROWS) {
                Messages(inbox.shown, artAuthority, actions, whenEmpty = closeFocus)
            } else {
                NoMessages(inbox.list, offlineOnly, actions)
            }
        }
    }
}

/** Why the list has nothing to show. */
@Composable
private fun NoMessages(list: InboxList, offlineOnly: Boolean, actions: NotificationActions) {
    val offline = offlineOnly && list != InboxList.EMPTY
    val failed = !offline && list == InboxList.FAILED
    val busy = !offline && list == InboxList.LOADING
    val offlineTitle = stringResource(R.string.android_common_offline_only_mode)
    val offlineHint = stringResource(R.string.android_share_connect_to_view)
    val emptyTitle = stringResource(R.string.notifications_empty_title)
    val emptyHint = stringResource(R.string.notifications_empty_subtitle)
    val failure = stringResource(R.string.notifications_load_failed)
    // A second try keeps the button it was pressed with.
    var hasFailed by remember { mutableStateOf(false) }
    SideEffect { if (failed) hasFailed = true }
    ListMessage(
        icon = when {
            offline -> Icons.Outlined.CloudOff
            failed -> Icons.Outlined.WarningAmber
            else -> Icons.Rounded.NotificationsNone
        },
        title = when {
            offline -> offlineTitle
            failed -> failure
            busy -> stringResource(R.string.notifications_loading)
            else -> emptyTitle
        },
        line = when {
            offline -> offlineHint
            failed -> stringResource(R.string.notifications_load_failed_hint)
            busy -> null
            else -> emptyHint
        },
        action = when {
            offline -> stringResource(MediaR.string.player_go_online)
            failed || (busy && hasFailed) -> stringResource(R.string.android_common_retry)
            else -> null
        },
        onAction = if (offline) actions.goOnline else actions.retry,
        busy = busy,
        failed = failed,
        roomFor = failure,
        roomForHints = listOf(
            ListHint(offlineTitle, offlineHint, hasButton = true),
            ListHint(emptyTitle, emptyHint),
        ),
    )
}

@Composable
private fun Messages(
    rows: List<InboxRow>,
    artAuthority: String,
    actions: NotificationActions,
    /** Takes the focus when no other message is left. */
    whenEmpty: FocusRequester,
) {
    val list = rememberLazyListState()
    // A row moves up when the one above it goes, right under a second tap.
    val place = remember { PressPlace() }
    val openers = remember { HashMap<String, FocusRequester>() }
    var focusNext by remember { mutableStateOf<String?>(null) }

    // At the top the newest message is in sight. Further down the list keeps its place.
    val first = rows.first().message.id
    val top = remember { arrayOf(first) }
    if (top[0] != first) {
        top[0] = first
        if (list.firstVisibleItemIndex == 0 && list.firstVisibleItemScrollOffset == 0) list.requestScrollToItem(0)
    }
    LaunchedEffect(focusNext) {
        val next = openers[focusNext ?: return@LaunchedEffect]
        if (next?.requestFocusIfPresent() != true) whenEmpty.requestFocusIfPresent()
        focusNext = null
    }

    LazyColumn(state = list, contentPadding = PaddingValues(bottom = 24.dp), modifier = Modifier.fillMaxWidth()) {
        itemsIndexed(rows, key = { _, row -> row.message.id }) { index, row ->
            val id = row.message.id
            Message(
                row = row,
                isLast = index == rows.lastIndex,
                artAuthority = artAuthority,
                opener = remember(id) { openers.getOrPut(id, ::FocusRequester) },
                onOpen = { if (place.press()) actions.open(row.message) },
                onDismiss = {
                    place.press()
                    // The next row takes its place, or the one before the last.
                    focusNext = (rows.getOrNull(index + 1) ?: rows.getOrNull(index - 1))?.message?.id.orEmpty()
                    actions.dismiss(id)
                },
            )
        }
    }
}

@Composable
private fun Message(
    row: InboxRow,
    isLast: Boolean,
    artAuthority: String,
    opener: FocusRequester,
    onOpen: () -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val share = row.message.sharePayload
    val words = shareWords(row.message)
    val age = shareAge(row.message.createdAt)
    val unread = stringResource(R.string.notifications_unread_dot_aria)
    // Three whole lines, so the text is as tall in every language.
    val small = type.bodySm.copy(lineHeightStyle = WholeLines)
    Box(Modifier.fillMaxWidth()) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .weight(1f)
                    .focusRequester(opener)
                    .clickable(enabled = share != null, onClick = onOpen)
                    .semantics { if (row.unread) stateDescription = unread }
                    .padding(start = 16.dp, top = 14.dp, bottom = 14.dp),
            ) {
                TrackArtwork(
                    coverArtId = share?.coverArtId,
                    artAuthority = artAuthority,
                    fallbackTitle = words.title,
                    size = 44.dp,
                    shape = SoulbeetShapes.xs,
                    fallbackKind = if (share?.isAlbum == true) ArtworkFallbackKind.ALBUM else ArtworkFallbackKind.TRACK,
                )
                Column(Modifier.weight(1f)) {
                    Text(
                        text = words.sentence(SpanStyle(colors.textPrimary, fontWeight = FontWeight.SemiBold)),
                        style = small,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (words.title.isNotEmpty()) {
                        Text(
                            text = words.title,
                            style = type.body.copy(fontWeight = FontWeight.SemiBold, lineHeightStyle = WholeLines),
                            color = colors.textPrimary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    Row {
                        // A long artist is cut, never the age.
                        if (words.artist.isNotEmpty()) {
                            Text(
                                text = words.artist,
                                style = small,
                                color = colors.textSecondary,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f, fill = false),
                            )
                        }
                        Text(
                            text = if (words.artist.isEmpty() || age.isEmpty()) age else " · $age",
                            style = small,
                            color = colors.textSecondary,
                            softWrap = false,
                        )
                    }
                }
            }
            DotsMenu(
                label = stringResource(R.string.android_common_more_options_item_cd, words.title),
                title = words.title,
                subtitle = words.sentence,
                dotsToEnd = 16.dp,
            ) {
                MenuEntry(Icons.Outlined.Close, stringResource(R.string.notifications_dismiss), onDismiss)
            }
        }
        if (row.unread) {
            Box(
                Modifier
                    .align(Alignment.CenterStart)
                    .padding(start = 4.dp)
                    .size(8.dp)
                    .background(colors.accentText, SoulbeetShapes.full),
            )
        }
        if (!isLast) {
            HorizontalDivider(
                color = colors.borderSubtle,
                modifier = Modifier.align(Alignment.BottomCenter).padding(horizontal = 16.dp),
            )
        }
    }
}
