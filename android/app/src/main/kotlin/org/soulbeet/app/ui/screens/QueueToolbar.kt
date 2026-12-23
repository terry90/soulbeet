package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.reachesOver

private val ToolGap = 12.dp
private val SaveIconSize = 20.dp
private val SaveIconGap = 6.dp

/** Which words fit beside each other. */
internal class ToolbarFit(private val room: Dp, count: Dp, number: Dp, save: Dp, clear: Dp, edit: Dp) {
    private val saveInWords = count + ToolGap + SaveIconSize + SaveIconGap + save + ToolGap + edit
    private val saveAsIcon = count + ToolGap + SaveIconSize + ToolGap + edit
    private val clearInWords = count + ToolGap + clear + ToolGap + edit
    private val clearAfterNumber = number + ToolGap + clear + ToolGap + edit

    val namesSave: Boolean = saveInWords <= room
    val namesSongs: Boolean = clearInWords - CLOSER <= room

    /** The gap before Done gives way before the word after the number does. */
    val gapToDone: Dp =
        if (clearInWords <= room || (!namesSongs && clearAfterNumber <= room)) ToolGap else ToolGap - CLOSER

    /**
     * With very large letters the number of songs goes below the buttons, which stay where they are.
     * It does so for Edit and Done alike, or the songs would move between them.
     */
    val wraps: Boolean = maxOf(clearAfterNumber - CLOSER, saveAsIcon) > room

    /** Otherwise Clear up next goes below with the number. */
    val clearsBesideDone: Boolean = clear + ToolGap + edit <= room

    private companion object {
        val CLOSER = 4.dp
    }
}

@Composable
internal fun QueueToolbar(
    count: Int,
    device: String?,
    editing: Boolean,
    canClear: Boolean,
    onSave: () -> Unit,
    onClear: () -> Unit,
    onEdit: () -> Unit,
    modifier: Modifier = Modifier,
    editFocus: FocusRequester = remember { FocusRequester() },
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val countStyle = type.body.copy(fontWeight = FontWeight.SemiBold)
    val wordStyle = type.bodySm.copy(fontWeight = FontWeight.Medium)
    val editStyle = type.bodySm.copy(fontWeight = FontWeight.SemiBold)
    val songs = pluralStringResource(R.plurals.player_song_count, count, count)
    val save = stringResource(R.string.playlists_save_playlist_btn)
    val clear = stringResource(R.string.player_clear_up_next)
    val edit = stringResource(R.string.modal_edit)
    val done = stringResource(R.string.modal_done)
    // Measured with 128 songs, so that a growing queue does not switch the words.
    val sample = pluralStringResource(R.plurals.player_song_count, SAMPLE_COUNT, SAMPLE_COUNT)

    BoxWithConstraints(modifier.fillMaxWidth()) {
        val measurer = rememberTextMeasurer()
        val density = LocalDensity.current
        val fit = remember(maxWidth, density, sample, save, clear, edit, done) {
            fun width(text: String, style: TextStyle) =
                with(density) { measurer.measure(text, style, softWrap = false, maxLines = 1).size.width.toDp() }
            ToolbarFit(
                room = maxWidth,
                count = width(sample, countStyle),
                number = width("$SAMPLE_COUNT", countStyle),
                save = width(save, wordStyle),
                clear = width(clear, wordStyle),
                edit = maxOf(width(edit, editStyle), width(done, editStyle)) + EditPadding * 2,
            )
        }

        val counted = @Composable { place: Modifier, short: Boolean ->
            Column(place) {
                Text(
                    text = if (short) "$count" else songs,
                    style = countStyle,
                    color = colors.textPrimary,
                    maxLines = 1,
                    modifier = Modifier.semantics { if (short) contentDescription = songs },
                )
                if (device != null) {
                    Text(
                        text = stringResource(R.string.player_on_device_badge, device),
                        style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 16.sp),
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        val clearButton = @Composable { place: Modifier ->
            ToolbarButton(clear, wordStyle, colors.crimsonText, place, enabled = canClear && editing, onClick = onClear)
        }
        val isClearBelow = editing && !fit.clearsBesideDone
        val isShort = editing && !fit.namesSongs
        val buttons = @Composable {
            when {
                isClearBelow -> Unit
                editing -> clearButton(Modifier)
                fit.namesSave ->
                    ToolbarButton(save, wordStyle, colors.textSecondary, withSaveIcon = true, onClick = onSave)
                else -> SaveIconButton(save, onSave)
            }
            Spacer(Modifier.width(if (editing) fit.gapToDone else ToolGap))
            EditButton(edit, done, editing, editStyle, editFocus, onEdit)
        }

        when {
            // Another device keeps its queue to itself: nothing here can edit or save it.
            device != null -> Row(Modifier.heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
                counted(Modifier.weight(1f), false)
            }
            fit.wraps -> Column {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    buttons()
                }
                if (fit.clearsBesideDone) {
                    counted(Modifier, false)
                } else {
                    // As high as it is while editing, and what stands there then is not seen.
                    Box(contentAlignment = Alignment.CenterStart) {
                        Row(
                            modifier = Modifier.fillMaxWidth().then(if (editing) Modifier else Unseen),
                            horizontalArrangement = Arrangement.SpaceBetween,
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            counted(Modifier, true)
                            clearButton(Modifier.weight(1f, fill = false).padding(start = ToolGap))
                        }
                        if (!editing) counted(Modifier, false)
                    }
                }
            }
            else -> Row(Modifier.heightIn(min = 48.dp), verticalAlignment = Alignment.CenterVertically) {
                counted(Modifier.weight(1f), isShort)
                buttons()
            }
        }
    }
}

private const val SAMPLE_COUNT = 128
private val Unseen = Modifier.alpha(0f).clearAndSetSemantics {}
private val EditPadding = 12.dp

/** Words without a box. What can be tapped reaches 8 dp over them. */
@Composable
private fun ToolbarButton(
    text: String,
    style: TextStyle,
    color: Color,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    withSaveIcon: Boolean = false,
    onClick: () -> Unit,
) {
    Row(
        modifier = modifier
            .reachesOver(start = 8.dp, end = 8.dp, vertical = 0.dp)
            .clip(SoulbeetShapes.sm)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .alpha(if (enabled) 1f else 0.4f)
            .heightIn(min = 48.dp)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (withSaveIcon) {
            Icon(Icons.AutoMirrored.Filled.PlaylistAdd, null, Modifier.size(SaveIconSize), tint = color)
            Spacer(Modifier.width(SaveIconGap))
        }
        Text(text = text, style = style, color = color)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SaveIconButton(label: String, onClick: () -> Unit) {
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(label) } },
        state = rememberTooltipState(),
        modifier = Modifier.reachesOver(start = 14.dp, end = 14.dp, vertical = 0.dp),
    ) {
        IconButton(onClick = onClick, modifier = Modifier.size(48.dp)) {
            Icon(
                imageVector = Icons.AutoMirrored.Filled.PlaylistAdd,
                contentDescription = label,
                tint = LocalSoulbeetColors.current.textSecondary,
                modifier = Modifier.size(SaveIconSize),
            )
        }
    }
}

/** Edit or Done, in a box as wide as the longer of the two. */
@Composable
private fun EditButton(
    edit: String,
    done: String,
    editing: Boolean,
    style: TextStyle,
    focus: FocusRequester,
    onClick: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    Box(
        modifier = Modifier
            .heightIn(min = 48.dp)
            .clip(SoulbeetShapes.sm)
            .focusRequester(focus)
            .clickable(role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Surface(
            color = colors.surface,
            shape = SoulbeetShapes.sm,
            border = BorderStroke(1.dp, colors.borderDefault),
        ) {
            Box(
                modifier = Modifier.heightIn(min = 40.dp).padding(horizontal = EditPadding),
                contentAlignment = Alignment.Center,
            ) {
                Text(edit, if (editing) Unseen else Modifier, style = style, color = colors.textPrimary, softWrap = false)
                Text(done, if (editing) Modifier else Unseen, style = style, color = colors.leafText, softWrap = false)
            }
        }
    }
}
