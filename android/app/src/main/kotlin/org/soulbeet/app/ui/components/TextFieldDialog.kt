package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.DialogProperties

/**
 * For a dialog with a text field, with [textFieldDialogWidth]. With the platform's width Android
 * measures a dialog twice, and a text field then asks for another layout in every frame.
 */
internal val TextFieldDialogProperties = DialogProperties(usePlatformDefaultWidth = false)

internal fun Modifier.textFieldDialogWidth(): Modifier = padding(horizontal = 24.dp).widthIn(max = 400.dp)
