package org.soulbeet.app.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

/** Without it Compose cuts the first and last line down to the letters. */
internal val WholeLines = LineHeightStyle(LineHeightStyle.Alignment.Center, LineHeightStyle.Trim.None)

/** Something a [ListMessage] can say besides a failure. */
internal data class ListHint(val title: String, val line: String, val hasButton: Boolean = false)

/**
 * Stands where a list would: nothing in it yet, still loading, failed, or not to be had now. Icon
 * and title keep their place in all of these. Show one and change what it says, so that TalkBack
 * reads the change.
 *
 * @param action the words of the one button.
 * @param actionIcon with it the button is the main one of the page.
 * @param busy the list is on its way: a spinner in place of [icon], the button held back.
 * @param failed the list could not be loaded, which trying again can mend.
 * @param roomFor the title for a list that failed. The place then always has the height of that
 *   title, a reason of two lines and the button, so that nothing around it moves. Longer reasons
 *   are cut.
 * @param roomForHints the longest things it says besides a failure. There is room for these too.
 */
@Composable
internal fun ListMessage(
    icon: ImageVector,
    title: String,
    modifier: Modifier = Modifier,
    line: String? = null,
    action: String? = null,
    actionIcon: ImageVector? = null,
    onAction: () -> Unit = {},
    busy: Boolean = false,
    failed: Boolean = false,
    roomFor: String? = null,
    roomForHints: List<ListHint> = emptyList(),
) {
    // Counts finished attempts: the same failure once more is new text, or TalkBack keeps silent.
    val finished = remember { intArrayOf(0) }
    val attempt = remember(busy) { if (busy) finished[0] else ++finished[0] }
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val tone = if (failed) colors.gold else colors.textSecondary
    val actionStyle = type.body.copy(fontWeight = FontWeight.SemiBold)
    Box(
        modifier = modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 48.dp),
        contentAlignment = Alignment.TopCenter,
    ) {
        for (hint in listOfNotNull(roomFor?.let { ListHint(it, "\n", hasButton = true) }) + roomForHints) {
            Column(Modifier.alpha(0f).clearAndSetSemantics {}) {
                // The icon and what is under it.
                Spacer(Modifier.height(56.dp))
                MessageWords(hint.title, hint.line)
                if (hint.hasButton) Text(" ", ActionRoom, style = actionStyle)
            }
        }
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Box(Modifier.size(44.dp), contentAlignment = Alignment.Center) {
                if (busy) {
                    CircularProgressIndicator(color = tone, strokeWidth = 2.dp, modifier = Modifier.size(28.dp))
                } else {
                    Icon(icon, contentDescription = null, tint = tone, modifier = Modifier.size(28.dp))
                }
            }
            MessageWords(
                title,
                line,
                Modifier
                    .padding(top = 12.dp)
                    .semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite },
                cut = failed && roomFor != null,
                attempt = attempt,
            )
            if (action != null) {
                // Held back by hand: a disabled button loses the keyboard focus.
                OutlinedButton(
                    onClick = { if (!busy) onAction() },
                    shape = SoulbeetShapes.full,
                    border = if (actionIcon == null) BorderStroke(1.dp, colors.borderDefault) else null,
                    colors = ButtonDefaults.outlinedButtonColors(
                        containerColor = if (actionIcon == null) colors.surfaceHighest else colors.leafSolid,
                        contentColor = if (actionIcon == null) colors.textPrimary else colors.leafInk,
                    ),
                    contentPadding = PaddingValues(horizontal = 20.dp, vertical = 8.dp),
                    modifier = Modifier
                        .padding(top = 20.dp)
                        .heightIn(min = 48.dp)
                        .alpha(if (busy) 0.5f else 1f)
                        .semantics { if (busy) disabled() },
                ) {
                    if (actionIcon != null) {
                        Icon(actionIcon, contentDescription = null, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                    }
                    Text(text = action, style = actionStyle)
                }
            }
        }
    }
}

/** As high as the button with its space above. */
private val ActionRoom = Modifier.padding(top = 20.dp).heightIn(min = 48.dp).padding(vertical = 8.dp)

@Composable
private fun MessageWords(
    title: String,
    line: String?,
    modifier: Modifier = Modifier,
    cut: Boolean = false,
    attempt: Int = 0,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Column(modifier, horizontalAlignment = Alignment.CenterHorizontally) {
        key(attempt) {
            Text(
                text = title,
                style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, lineHeightStyle = WholeLines, lineBreak = LineBreak.Heading),
                color = colors.textPrimary,
                textAlign = TextAlign.Center,
            )
            if (line != null) {
                Text(
                    text = line,
                    style = type.bodySm.copy(lineHeight = 20.sp, lineHeightStyle = WholeLines, lineBreak = LineBreak.Heading),
                    color = colors.textSecondary,
                    textAlign = TextAlign.Center,
                    maxLines = if (cut) 2 else Int.MAX_VALUE,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
        }
    }
}
