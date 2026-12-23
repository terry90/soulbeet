package org.soulbeet.app.ui.screens

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.filled.ArrowDownward
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Remove
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.ButtonDefaults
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
import org.soulbeet.app.ui.components.textFieldDialogWidth

/** Moves a song one place at a time, for the keyboard, a screen reader and an unsteady hand. */
@Composable
internal fun MoveSongDialog(
    row: QueueRow,
    range: IntRange?,
    isEndless: Boolean,
    spoken: String,
    onMove: (to: Int) -> Unit,
    onPromote: () -> Unit,
    onRemove: () -> Unit,
    onClose: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Dialog(onDismissRequest = onClose) {
        Surface(
            color = colors.surfaceHigh,
            shape = SoulbeetShapes.lg,
            modifier = Modifier.widthIn(max = 360.dp).fillMaxWidth(),
        ) {
            Column(Modifier.verticalScroll(rememberScrollState()).padding(vertical = 8.dp)) {
                Column(Modifier.padding(horizontal = 16.dp, vertical = 8.dp)) {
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
                }
                if (isEndless) {
                    DialogRow(Icons.AutoMirrored.Filled.PlaylistAdd, R.string.player_add_to_up_next, onClick = onPromote)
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
                Spoken(spoken)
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
            .padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, null, Modifier.size(20.dp), tint = color)
        Text(
            text = stringResource(label),
            style = LocalSoulbeetTypography.current.body.copy(fontWeight = FontWeight.Medium),
            color = color,
        )
    }
}

/** Asks for the name. It stays when saving fails, so that it can be tried again. */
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

    AlertDialog(
        onDismissRequest = close,
        properties = TextFieldDialogProperties,
        modifier = Modifier.textFieldDialogWidth(),
        containerColor = colors.surfaceHigh,
        title = {
            Text(stringResource(R.string.playlists_save_playlist_btn), style = type.titleMd, color = colors.textPrimary)
        },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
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
                        .fillMaxWidth()
                        .focusRequester(field)
                        .semantics { contentDescription = label },
                )
                // Not again after the phone was turned.
                LaunchedEffect(Unit) {
                    if (!hadFocus) field.requestFocus()
                    hadFocus = true
                }
                val problem = dialog.error ?: dialog.blocked?.let { stringResource(it) }
                if (problem != null) {
                    Text(
                        text = problem,
                        style = type.bodySm,
                        color = colors.crimsonText,
                        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                    )
                }
            }
        },
        confirmButton = {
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
                )
            }
        },
        dismissButton = {
            TextButton(onClick = close) {
                Text(stringResource(R.string.modal_cancel), color = colors.textSecondary)
            }
        },
    )
}

private const val MAX_NAME = 255
