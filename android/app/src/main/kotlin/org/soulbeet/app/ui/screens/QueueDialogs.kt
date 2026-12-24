package org.soulbeet.app.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import org.soulbeet.app.R
import org.soulbeet.app.SaveQueueUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.TextFieldDialogProperties
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.components.textFieldDialogWidth

/** Both dialogs start and end their words here. */
private val DialogMargin = 20.dp

/** What a text button keeps free beside its words. */
private val ButtonInset = 12.dp

/** The room that is empty on the left of an icon. */
private val IconInset = 3.dp

@Composable
private fun QueueDialog(onClose: () -> Unit, content: @Composable ColumnScope.() -> Unit) {
    Dialog(
        onDismissRequest = onClose,
        properties = TextFieldDialogProperties,
    ) {
        Surface(
            color = LocalSoulbeetColors.current.surfaceHigh,
            shape = SoulbeetShapes.lg,
            modifier = Modifier.textFieldDialogWidth().fillMaxWidth(),
        ) {
            Column(content = content)
        }
    }
}

/** Moves a song one place at a time, for the keyboard, a screen reader and an unsteady hand. */
@Composable
internal fun MoveSongDialog(
    row: QueueRow,
    range: IntRange?,
    isEndless: Boolean,
    wasEndless: Boolean,
    count: Int,
    onMove: (to: Int) -> Unit,
    onPromote: () -> Unit,
    onRemove: () -> Unit,
    onClose: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    QueueDialog(onClose) {
        Column(Modifier.verticalScroll(rememberScrollState())) {
            Column(Modifier.padding(horizontal = DialogMargin, vertical = 16.dp)) {
                Text(
                    text = row.entry.track.title,
                    style = type.body.copy(lineHeight = 20.sp, fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.semantics { heading() },
                )
                Text(
                    text = row.entry.track.artistName,
                    style = type.bodySm,
                    color = colors.textSecondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = stringResource(R.string.player_queue_place, row.at + 1, count),
                    style = type.bodySm.copy(fontFeatureSettings = "tnum"),
                    color = colors.textSecondary,
                    modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                )
            }
            HorizontalDivider(color = colors.borderSubtle)
            Column(Modifier.padding(vertical = 8.dp)) {
                if (wasEndless) {
                    DialogRow(
                        icon = Icons.AutoMirrored.Filled.PlaylistAdd,
                        label = R.string.player_add_to_up_next,
                        // Moving it up among the queued songs has already added it to them.
                        enabled = isEndless,
                        onClick = onPromote,
                    )
                }
                DialogRow(
                    icon = Icons.Filled.ArrowUpward,
                    label = R.string.player_move_up,
                    enabled = range != null && row.at > range.first,
                    onClick = { onMove(row.at - 1) },
                )
                DialogRow(
                    icon = Icons.Filled.ArrowDownward,
                    label = R.string.player_move_down,
                    enabled = range != null && row.at < range.last,
                    onClick = { onMove(row.at + 1) },
                )
                DialogRow(Icons.Filled.Remove, R.string.player_remove_from_queue, color = colors.crimsonText, onClick = onRemove)
            }
        }
    }
}

/** Says [text] to a screen reader whenever it changes. */
@Composable
internal fun Spoken(text: String) {
    Box(
        Modifier.size(1.dp).semantics {
            liveRegion = LiveRegionMode.Polite
            contentDescription = text
        },
    )
}

@Composable
private fun DialogRow(
    icon: ImageVector,
    label: Int,
    enabled: Boolean = true,
    color: Color = LocalSoulbeetColors.current.textPrimary,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .alpha(if (enabled) 1f else 0.4f)
            .heightIn(min = 48.dp)
            .padding(start = DialogMargin - IconInset, end = DialogMargin),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(20.dp), tint = color)
        Text(
            text = stringResource(label),
            style = LocalSoulbeetTypography.current.body.copy(
                fontSize = 14.sp,
                lineHeight = 20.sp,
                fontWeight = FontWeight.Medium,
            ),
            color = color,
        )
    }
}

/** Asks for the name. It stays when saving fails, so that it can be tried again. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun SaveQueueDialog(dialog: SaveQueueUi, onSave: (name: String) -> Unit, onClose: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val proposed = stringResource(R.string.playlists_queue_playlist_default)
    var name by rememberSaveable { mutableStateOf(proposed) }
    val field = remember { FocusRequester() }
    var hadFocus by rememberSaveable { mutableStateOf(false) }
    val ready = dialog.blocked == null && name.isNotBlank()
    val save = { if (ready && !dialog.saving) onSave(name) }
    val close = { if (!dialog.saving) onClose() }

    QueueDialog(close) {
        Column(
            Modifier
                .weight(1f, fill = false)
                .verticalScroll(rememberScrollState())
                .padding(start = DialogMargin, top = DialogMargin, end = DialogMargin),
        ) {
            Text(
                text = stringResource(R.string.playlists_save_playlist_btn),
                style = type.titleMd,
                color = colors.textPrimary,
                modifier = Modifier.semantics { heading() },
            )
            Text(
                text = pluralStringResource(R.plurals.playlists_songs_in_order, dialog.songIds.size, dialog.songIds.size),
                style = type.bodySm,
                color = colors.textSecondary,
            )
            val label = stringResource(R.string.playlists_name_label)
            OutlinedTextField(
                value = name,
                onValueChange = { name = it.take(MAX_NAME) },
                readOnly = dialog.saving,
                singleLine = true,
                textStyle = type.body,
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.Sentences,
                    imeAction = ImeAction.Done,
                ),
                keyboardActions = KeyboardActions(onDone = { save() }),
                modifier = Modifier
                    .padding(top = 16.dp)
                    .fillMaxWidth()
                    .focusRequester(field)
                    .semantics { contentDescription = label },
            )
            // Not again after the phone was turned.
            LaunchedEffect(Unit) { if (!hadFocus) hadFocus = field.requestFocusIfPresent() }
            Text(
                text = (dialog.error ?: dialog.blocked)?.let { stringResource(it) }.orEmpty(),
                style = type.bodySm,
                color = colors.crimsonText,
                // Always as high as two lines, so that the buttons stay where they are.
                minLines = 2,
                modifier = Modifier
                    .padding(top = 8.dp)
                    .semantics { liveRegion = LiveRegionMode.Polite },
            )
        }
        FlowRow(Modifier.fillMaxWidth().padding(horizontal = DialogMargin - ButtonInset, vertical = 8.dp)) {
            TextButton(onClick = close) {
                Text(stringResource(R.string.modal_cancel), color = colors.textSecondary)
            }
            // It ends on the right, also when it needs a line of its own.
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                TextButton(
                    onClick = save,
                    enabled = ready || dialog.saving,
                    colors = ButtonDefaults.textButtonColors(
                        contentColor = colors.leafText,
                        disabledContentColor = colors.textDisabled,
                    ),
                ) {
                    val saving = stringResource(R.string.modal_saving)
                    val words = listOf(stringResource(R.string.settings_save), stringResource(R.string.modal_retry))
                    ChangingWords(
                        words = words,
                        showing = if (dialog.saving) saving else words[if (dialog.error == null) 0 else 1],
                        working = saving,
                        contentAlignment = Alignment.CenterEnd,
                    )
                }
            }
        }
    }
}

private const val MAX_NAME = 255
