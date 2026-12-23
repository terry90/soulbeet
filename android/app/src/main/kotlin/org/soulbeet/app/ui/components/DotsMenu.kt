package org.soulbeet.app.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CornerSize
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.Check
import androidx.compose.material.icons.outlined.Close
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.MutableState
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupPositionProvider
import androidx.compose.ui.window.PopupProperties
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

/** What the player and the tabs cover at the end of the page. */
val LocalPageEnd = compositionLocalOf { 0.dp }

private val PageMargin = 16.dp
private val Gap = 4.dp

/** The most a menu takes, and always takes when an entry has a hint. */
private val MenuWidth = 280.dp
private val MenuPadding = 6.dp

/** From the last of the dots to the end of their 48 dp button. */
internal val DotsToEnd = 22.dp

private val LocalCloseMenu = compositionLocalOf<() -> Unit> { {} }

enum class MenuTone {
    PLAIN,
    ACCENT,

    /** Takes something away. Last in its menu, behind a [MenuDivider]. */
    DANGER,
}

/**
 * Three dots and the entries behind them. [title] and [subtitle] head the sheet of a small window, and
 * with [named] the menu too.
 */
@Composable
fun DotsMenu(
    label: String,
    title: String,
    modifier: Modifier = Modifier,
    subtitle: String? = null,
    named: Boolean = false,
    /** The dots stand in a circle, as in a row of buttons. */
    circle: Boolean = false,
    enabled: Boolean = true,
    /** Something chosen here is under way. */
    busy: Boolean = false,
    tint: Color = LocalSoulbeetColors.current.textSecondary,
    /** From the last of the dots to the end of their button. Less than the default moves them out of its middle. */
    dotsToEnd: Dp = DotsToEnd,
    /** Asked at every press. */
    takesPress: () -> Boolean = { true },
    // The dots of a row can be out of sight after the turn. Their menu would come up when the list gets there.
    open: MutableState<Boolean> =
        if (circle) rememberThroughTurn(title, false) else remember { mutableStateOf(false) },
    dots: Modifier = Modifier,
    entries: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    var isOpen by open
    Box(modifier) {
        IconButton(
            onClick = { if (!busy && takesPress()) isOpen = true },
            enabled = enabled,
            modifier = dots
                .size(48.dp)
                .then(if (circle) Modifier.quietCircle(enabled) else Modifier)
                .semantics { contentDescription = label },
        ) {
            if (busy) {
                CircularProgressIndicator(
                    modifier = Modifier.size(20.dp),
                    strokeWidth = 2.dp,
                    color = colors.leafText,
                    trackColor = colors.surfaceHighest,
                )
            } else {
                Icon(
                    imageVector = Icons.Filled.MoreVert,
                    contentDescription = null,
                    tint = if (isOpen) colors.textPrimary else tint,
                    modifier = Modifier.offset(x = DotsToEnd - dotsToEnd).size(20.dp),
                )
            }
        }
        if (isOpen) {
            Menu(
                title = title,
                subtitle = subtitle,
                named = named,
                fromEnd = if (circle) 0.dp else dotsToEnd,
                onClose = { isOpen = false },
                entries = entries,
                content = content,
            )
        }
    }
}

/** The look of every round button beside Play. */
@Composable
internal fun Modifier.quietCircle(enabled: Boolean): Modifier {
    val colors = LocalSoulbeetColors.current
    return alpha(if (enabled) 1f else 0.5f)
        .clip(SoulbeetShapes.full)
        .background(colors.surfaceHigh)
        .border(1.dp, colors.borderDefault, SoulbeetShapes.full)
}

/** What opens at the button it stands beside. [fromEnd] is from the end of that button to the end of the menu. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun Menu(
    title: String,
    subtitle: String?,
    named: Boolean = false,
    fromEnd: Dp,
    onClose: () -> Unit,
    entries: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    // Null until the menu is measured. False when it has no room on either side of its button.
    var fits by remember { mutableStateOf<Boolean?>(null) }
    if (fits == false) {
        ModalBottomSheet(
            onDismissRequest = onClose,
            sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            shape = SoulbeetShapes.lg.copy(bottomStart = CornerSize(0.dp), bottomEnd = CornerSize(0.dp)),
            containerColor = colors.surfaceHigh,
            contentColor = colors.textPrimary,
            scrimColor = colors.scrim,
            dragHandle = null,
        ) {
            SheetHead(title, subtitle, onClose)
            HorizontalDivider(color = colors.borderDefault, modifier = Modifier.padding(horizontal = PageMargin))
            Column(
                entries
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .navigationBarsPadding()
                    .padding(start = 6.dp, end = 6.dp, top = 6.dp, bottom = 16.dp),
            ) {
                CompositionLocalProvider(LocalCloseMenu provides onClose) { content() }
            }
        }
        return
    }

    val density = LocalDensity.current
    val view = LocalView.current
    val safe = WindowInsets.safeDrawing.asPaddingValues()
    val pageEnd = LocalPageEnd.current
    val place = with(density) {
        MenuPlace(
            window = { IntSize(view.rootView.width, view.rootView.height) },
            margin = PageMargin.roundToPx(),
            gap = Gap.roundToPx(),
            fromEnd = fromEnd.roundToPx(),
            top = safe.calculateTopPadding().roundToPx(),
            end = if (pageEnd > 0.dp) pageEnd.roundToPx() else (safe.calculateBottomPadding() + PageMargin).roundToPx(),
            onPlaced = { fits = it },
        )
    }
    Popup(
        popupPositionProvider = place,
        onDismissRequest = onClose,
        properties = PopupProperties(focusable = true),
    ) {
        Surface(
            shape = SoulbeetShapes.md,
            color = colors.surfaceHigh,
            contentColor = colors.textPrimary,
            border = BorderStroke(1.dp, colors.borderDefault),
            shadowElevation = 8.dp,
            modifier = entries.alpha(if (fits == true) 1f else 0f),
        ) {
            Column(
                Modifier
                    .widthIn(min = 208.dp, max = MenuWidth)
                    .width(IntrinsicSize.Max)
                    .padding(MenuPadding),
            ) {
                if (named) MenuHead(title, subtitle)
                CompositionLocalProvider(LocalCloseMenu provides onClose) { content() }
            }
        }
    }
}

/** Under the button, above it when there is no room, inside the margins of the page. */
internal class MenuPlace(
    private val window: () -> IntSize,
    private val margin: Int,
    private val gap: Int,
    private val fromEnd: Int,
    private val top: Int,
    private val end: Int,
    private val onPlaced: (fits: Boolean) -> Unit,
) : PopupPositionProvider {
    override fun calculatePosition(
        anchorBounds: IntRect,
        windowSize: IntSize,
        layoutDirection: LayoutDirection,
        popupContentSize: IntSize,
    ): IntOffset {
        val page = window()
        val below = anchorBounds.bottom + gap
        val above = anchorBounds.top - gap - popupContentSize.height
        val fitsBelow = below + popupContentSize.height <= page.height - end
        onPlaced(fitsBelow || above >= top)
        val x = (anchorBounds.right - fromEnd).coerceAtMost(page.width - margin) - popupContentSize.width
        return IntOffset(x.coerceAtLeast(margin), if (fitsBelow) below else above)
    }
}

/** What the menu is about, on the line of its entries. */
@Composable
private fun MenuHead(title: String, subtitle: String?) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(Modifier.fillMaxWidth().padding(start = 10.dp, end = 10.dp, top = 6.dp, bottom = 2.dp)) {
        Text(
            text = title,
            style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold),
            color = colors.textPrimary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.semantics { heading() },
        )
        subtitle?.let {
            Text(
                text = it,
                style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 17.sp),
                color = colors.textSecondary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
    MenuDivider()
}

@Composable
private fun SheetHead(title: String, subtitle: String?, onClose: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, top = 12.dp, bottom = 12.dp),
    ) {
        Column(Modifier.weight(1f)) {
            subtitle?.let {
                Text(
                    text = it,
                    style = type.bodySm.copy(fontSize = 13.sp, lineHeight = 18.sp),
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                text = title,
                style = type.titleMd.copy(fontSize = 17.sp, lineHeight = 24.sp, fontWeight = FontWeight.SemiBold),
                color = colors.textPrimary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { heading() },
            )
        }
        IconButton(onClick = onClose, modifier = Modifier.offset(x = (-1).dp).size(48.dp)) {
            Icon(
                imageVector = Icons.Outlined.Close,
                contentDescription = stringResource(R.string.android_common_close),
                tint = colors.textSecondary,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

/** An entry of a [DotsMenu]. It closes the menu before it acts. */
@Composable
fun MenuEntry(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    /** Under the label. Why the entry is off, if it is. */
    hint: String? = null,
    tone: MenuTone = MenuTone.PLAIN,
    enabled: Boolean = true,
    /** How many wait behind it, at the end of the entry. */
    count: String? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val close = LocalCloseMenu.current
    val word = when (tone) {
        MenuTone.PLAIN -> colors.textPrimary
        MenuTone.ACCENT -> colors.accentText
        MenuTone.DANGER -> colors.crimsonText
    }
    val strength = if (enabled) 1f else 0.5f
    Row(
        modifier = Modifier
            .then(if (hint != null) Modifier.widthIn(min = MenuWidth - MenuPadding * 2) else Modifier)
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .clickable(enabled = enabled, role = Role.Button) {
                close()
                onClick()
            }
            .heightIn(min = 48.dp)
            .padding(horizontal = 10.dp, vertical = 14.dp),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = if (tone == MenuTone.PLAIN) colors.textSecondary else word,
            modifier = Modifier.size(20.dp).alpha(strength),
        )
        Spacer(Modifier.width(12.dp))
        Column(if (count != null) Modifier.weight(1f).alignByBaseline() else Modifier) {
            Text(
                text = label,
                style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium),
                color = word,
                modifier = Modifier.alpha(strength),
            )
            hint?.let {
                Text(
                    text = it,
                    style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 17.sp),
                    color = colors.textSecondary,
                )
            }
        }
        count?.let {
            Text(
                text = it,
                style = type.monoSm.copy(lineHeight = 20.sp),
                color = colors.textSecondary,
                modifier = Modifier.alignByBaseline().padding(start = 12.dp),
            )
        }
    }
}

/** Something that is on or off. It closes the menu before it acts. */
@Composable
internal fun MenuSwitch(icon: ImageVector, label: String, isOn: Boolean, onToggle: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val close = LocalCloseMenu.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .toggleable(value = isOn, role = Role.Switch) {
                close()
                onToggle()
            }
            .heightIn(min = 48.dp)
            .padding(horizontal = 10.dp),
    ) {
        Icon(icon, contentDescription = null, tint = colors.textSecondary, modifier = Modifier.size(20.dp))
        Spacer(Modifier.width(12.dp))
        Text(
            text = label,
            style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium),
            color = colors.textPrimary,
            modifier = Modifier.weight(1f),
        )
        Spacer(Modifier.width(12.dp))
        Switch(
            checked = isOn,
            onCheckedChange = null,
            colors = SwitchDefaults.colors(
                checkedThumbColor = colors.leafInk,
                checkedTrackColor = colors.leafSolid,
                checkedBorderColor = colors.leafSolid,
                uncheckedThumbColor = colors.textSecondary,
                uncheckedTrackColor = colors.surfaceHighest,
                uncheckedBorderColor = colors.borderDefault,
            ),
        )
    }
}

/** Heads the entries of a group. */
@Composable
internal fun MenuTitle(text: String) {
    Text(
        text = text,
        style = LocalSoulbeetTypography.current.bodySm.copy(
            fontSize = 12.sp, lineHeight = 16.sp, fontWeight = FontWeight.Medium,
        ),
        color = LocalSoulbeetColors.current.textSecondary,
        modifier = Modifier
            .padding(start = 10.dp, end = 10.dp, top = 10.dp, bottom = 4.dp)
            .semantics { heading() },
    )
}

/** One of several, with a tick when it is the chosen one. It closes the menu before it acts. */
@Composable
internal fun MenuChoice(label: String, isChosen: Boolean, onClick: () -> Unit, detail: String? = null) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val close = LocalCloseMenu.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        modifier = Modifier
            .widthIn(min = MenuWidth - MenuPadding * 2)
            .fillMaxWidth()
            .clip(SoulbeetShapes.sm)
            .selectable(selected = isChosen, role = Role.RadioButton) {
                close()
                onClick()
            }
            .heightIn(min = 48.dp)
            .padding(horizontal = 10.dp, vertical = 14.dp),
    ) {
        Box(Modifier.size(20.dp), contentAlignment = Alignment.Center) {
            if (isChosen) Icon(Icons.Outlined.Check, null, Modifier.size(18.dp), tint = colors.accentText)
        }
        Text(
            text = label,
            style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium),
            color = colors.textPrimary,
            modifier = Modifier.weight(1f),
        )
        detail?.let {
            Text(
                text = it,
                style = type.bodySm.copy(fontSize = 13.sp, lineHeight = 19.sp),
                color = colors.textSecondary,
            )
        }
    }
}

@Composable
fun MenuDivider() {
    HorizontalDivider(
        color = LocalSoulbeetColors.current.borderDefault,
        modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
    )
}
