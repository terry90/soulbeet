package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.outlined.QueueMusic
import androidx.compose.material.icons.automirrored.outlined.TrendingUp
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.Favorite
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.AutoAwesome
import androidx.compose.material.icons.outlined.CloudDone
import androidx.compose.material.icons.outlined.MusicNote
import androidx.compose.material.icons.outlined.Person
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.collapse
import androidx.compose.ui.semantics.expand
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import kotlinx.coroutines.flow.first
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.LocalPageEnd
import org.soulbeet.app.ui.localizedLabel

private val Gap = 4.dp
private val ListPadding = 6.dp
private val OptionHeight = 48.dp

private val LibraryCategory.icon: ImageVector
    get() = when (this) {
        LibraryCategory.PLAYLISTS -> Icons.AutoMirrored.Outlined.QueueMusic
        LibraryCategory.TRACKS -> Icons.Outlined.MusicNote
        LibraryCategory.ALBUMS -> Icons.Outlined.Album
        LibraryCategory.ARTISTS -> Icons.Outlined.Person
        LibraryCategory.STARRED -> Icons.Filled.Favorite
        LibraryCategory.DISCOVERY -> Icons.Outlined.AutoAwesome
        LibraryCategory.STATS -> Icons.AutoMirrored.Outlined.TrendingUp
        LibraryCategory.OFFLINE -> Icons.Outlined.CloudDone
    }

/** The button with the section of Library that is open. It opens the list of all of them. */
@Composable
internal fun LibrarySectionPicker(
    current: LibraryCategory,
    onSelect: (LibraryCategory) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sections = stringResource(R.string.library_sections_aria)
    var open by rememberSaveable { mutableStateOf(false) }
    var width by remember { mutableIntStateOf(0) }
    Box(modifier.fillMaxWidth().onSizeChanged { width = it.width }) {
        Surface(
            color = colors.surface,
            contentColor = colors.textPrimary,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderSubtle),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable(role = Role.DropdownList, onClickLabel = sections) { open = true }
                    .semantics {
                        if (open) collapse { open = false; true } else expand { open = true; true }
                    }
                    .heightIn(min = 56.dp)
                    .padding(horizontal = 16.dp, vertical = 8.dp),
            ) {
                Icon(current.icon, contentDescription = null, tint = colors.accentText, modifier = Modifier.size(20.dp))
                Spacer(Modifier.width(12.dp))
                EndIfRoom(
                    modifier = Modifier.weight(1f),
                    start = { Text(current.localizedLabel(), style = type.titleMd, color = colors.textPrimary) },
                    end = {
                        Text(
                            text = stringResource(R.string.library_title),
                            style = type.body.copy(fontSize = 14.sp, fontWeight = FontWeight.Normal),
                            color = colors.textSecondary,
                            softWrap = false,
                        )
                    },
                )
                Spacer(Modifier.width(8.dp))
                Icon(
                    imageVector = if (open) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore,
                    contentDescription = null,
                    tint = colors.textSecondary,
                    modifier = Modifier.size(24.dp),
                )
            }
        }
        if (open) {
            Sections(
                current = current,
                name = sections,
                width = width,
                onClose = { open = false },
                onSelect = {
                    open = false
                    onSelect(it)
                },
            )
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Sections(
    current: LibraryCategory,
    name: String,
    width: Int,
    onClose: () -> Unit,
    onSelect: (LibraryCategory) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val density = LocalDensity.current
    val safe = WindowInsets.safeDrawing.asPaddingValues()
    val page = LocalView.current.rootView
    val top = safe.calculateTopPadding() + Gap
    val end = maxOf(LocalPageEnd.current, safe.calculateBottomPadding()) + Gap
    val place = with(density) {
        SectionsPlace(page = { page.height }, gap = Gap.roundToPx(), top = top.roundToPx(), end = end.roundToPx())
    }
    Popup(
        popupPositionProvider = place,
        onDismissRequest = onClose,
        properties = PopupProperties(focusable = true),
    ) {
        Surface(
            color = colors.surfaceHigh,
            contentColor = colors.textPrimary,
            shape = SoulbeetShapes.md,
            border = BorderStroke(1.dp, colors.borderDefault),
            shadowElevation = 8.dp,
            modifier = with(density) {
                Modifier
                    .width(width.toDp())
                    .heightIn(max = (page.height.toDp() - top - end).coerceAtLeast(OptionHeight * 2))
            }.onPreviewKeyEvent {
                (it.key == Key.Escape).also { escape -> if (escape) onClose() }
            },
        ) {
            // A page too low for all of them opens with the chosen one in view.
            val scroll = rememberScrollState()
            val chosenPlace = remember { BringIntoViewRequester() }
            LaunchedEffect(Unit) {
                snapshotFlow { scroll.viewportSize }.first { it > 0 }
                chosenPlace.bringIntoView()
            }
            Column(
                Modifier
                    .verticalScroll(scroll)
                    .padding(ListPadding)
                    .selectableGroup()
                    .semantics { paneTitle = name },
            ) {
                for (section in LibraryCategory.entries) {
                    val chosen = section == current
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier
                            .fillMaxWidth()
                            .then(if (chosen) Modifier.bringIntoViewRequester(chosenPlace) else Modifier)
                            .clip(SoulbeetShapes.sm)
                            .background(if (chosen) colors.surfaceHighest else colors.surfaceHigh)
                            .selectable(selected = chosen) { onSelect(section) }
                            .heightIn(min = OptionHeight)
                            .padding(start = 10.dp, end = 10.dp, top = 6.dp, bottom = 6.dp),
                    ) {
                        Icon(
                            imageVector = section.icon,
                            contentDescription = null,
                            tint = if (section == LibraryCategory.STARRED) colors.accentText else colors.textSecondary,
                            modifier = Modifier.size(20.dp),
                        )
                        Spacer(Modifier.width(12.dp))
                        Text(
                            text = section.localizedLabel(),
                            style = type.body,
                            color = colors.textPrimary,
                            modifier = Modifier.weight(1f),
                        )
                        // As wide as the arrow of the button above.
                        Box(Modifier.padding(start = 8.dp).size(24.dp), contentAlignment = Alignment.Center) {
                            if (chosen) {
                                Icon(
                                    imageVector = Icons.Filled.Check,
                                    contentDescription = null,
                                    tint = colors.accentText,
                                    modifier = Modifier.size(16.dp),
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Under the button, above it when that is the side with room, and over it on a page too low for both. */
internal class SectionsPlace(
    private val page: () -> Int,
    private val gap: Int,
    private val top: Int,
    private val end: Int,
) : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ): IntOffset {
        val below = anchorBounds.bottom + gap
        val above = anchorBounds.top - gap - popupContentSize.height
        val lowest = page() - end - popupContentSize.height
        val y = when {
            below <= lowest -> below
            above >= top -> above
            else -> lowest.coerceAtLeast(top)
        }
        return IntOffset(anchorBounds.left, y)
    }
}

/** Shows [end] only while [start] keeps its whole line. */
@Composable
private fun EndIfRoom(start: @Composable () -> Unit, end: @Composable () -> Unit, modifier: Modifier = Modifier) {
    Layout(contents = listOf(start, end), modifier = modifier) { (starts, ends), constraints ->
        val room = constraints.copy(minWidth = 0, minHeight = 0)
        val extra = ends.first()
        val needed = extra.maxIntrinsicWidth(constraints.maxHeight)
        val whole = starts.first().maxIntrinsicWidth(constraints.maxHeight)
        val fits = whole + Gap.roundToPx() * 2 + needed <= constraints.maxWidth
        val first = starts.first().measure(room)
        val second = if (fits) extra.measure(room) else null
        val height = maxOf(first.height, second?.height ?: 0)
        layout(constraints.maxWidth, height) {
            first.placeRelative(0, (height - first.height) / 2)
            second?.placeRelative(constraints.maxWidth - second.width, (height - second.height) / 2)
        }
    }
}
