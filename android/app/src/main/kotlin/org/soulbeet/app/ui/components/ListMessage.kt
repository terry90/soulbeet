package org.soulbeet.app.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

/** Without it Compose cuts the first and last line down to the letters. */
private val WholeLines = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None)

/**
 * Stands where a list would: nothing in it yet, still loading, failed, or not to be had now. Icon
 * and title keep their place in all of these. Show one and change what it says, so that TalkBack
 * reads the change.
 *
 * @param action the words of the one button.
 * @param busy the list is on its way: a spinner in place of [icon], the button held back.
 * @param failed the list could not be loaded, which trying again can mend.
 */
@Composable
internal fun ListMessage(
    icon: ImageVector,
    title: String,
    modifier: Modifier = Modifier,
    line: String? = null,
    action: String? = null,
    onAction: () -> Unit = {},
    busy: Boolean = false,
    failed: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val tone = if (failed) colors.gold else colors.textSecondary
    Column(
        modifier = modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 48.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(Modifier.size(44.dp), contentAlignment = Alignment.Center) {
            if (busy) {
                CircularProgressIndicator(color = tone, strokeWidth = 2.dp, modifier = Modifier.size(28.dp))
            } else {
                Icon(icon, contentDescription = null, tint = tone, modifier = Modifier.size(28.dp))
            }
        }
        Column(
            modifier = Modifier
                .padding(top = 12.dp)
                .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                text = title,
                style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, lineHeightStyle = WholeLines),
                color = colors.textPrimary,
                textAlign = TextAlign.Center,
            )
            if (line != null) {
                Text(
                    text = line,
                    style = type.bodySm.copy(lineHeight = 20.sp, lineHeightStyle = WholeLines),
                    color = colors.textSecondary,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
        }
        if (action != null) {
            OutlinedButton(
                onClick = onAction,
                enabled = !busy,
                shape = SoulbeetShapes.full,
                border = BorderStroke(1.dp, colors.borderDefault),
                colors = ButtonDefaults.outlinedButtonColors(
                    containerColor = colors.surfaceHighest,
                    disabledContainerColor = colors.surfaceHighest,
                    contentColor = colors.textPrimary,
                    disabledContentColor = colors.textMuted,
                ),
                modifier = Modifier.padding(top = 20.dp).heightIn(min = 48.dp),
            ) {
                Text(text = action, style = type.body.copy(fontWeight = FontWeight.SemiBold))
            }
        }
    }
}
