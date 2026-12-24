package org.soulbeet.app.ui.screens

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.data.OfflineQuestion
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography

/** Says what ends on this phone before Offline only goes on. */
@Composable
internal fun OfflineQuestionDialog(question: OfflineQuestion, onAgree: () -> Unit, onClose: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val lines = listOfNotNull(
        question.device?.let { stringResource(R.string.modal_offline_ask_device, it) },
        R.string.modal_offline_ask_requested.takeIf { question.requested }?.let { stringResource(it) },
        R.string.modal_offline_ask_unanswered.takeIf { question.unanswered }?.let { stringResource(it) },
        R.string.modal_offline_ask_copying.takeIf { question.copying }?.let { stringResource(it) },
    )
    AlertDialog(
        onDismissRequest = onClose,
        containerColor = colors.surfaceHigh,
        title = { Text(stringResource(R.string.modal_offline_ask), style = type.titleMd, color = colors.textPrimary) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                lines.forEach { Text(it, style = type.bodySm, color = colors.textSecondary) }
            }
        },
        confirmButton = {
            TextButton(onClick = onAgree, modifier = Modifier.heightIn(min = 48.dp)) {
                Text(stringResource(R.string.modal_offline_turn_on), color = colors.gold)
            }
        },
        dismissButton = {
            TextButton(onClick = onClose, modifier = Modifier.heightIn(min = 48.dp)) {
                Text(stringResource(R.string.modal_cancel), color = colors.textSecondary)
            }
        },
    )
}
