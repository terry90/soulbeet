package org.soulbeet.app.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp

/**
 * The words of a place that says different things, such as a button while it works. All of them lie
 * over each other, so the place always has the size of the longest and nothing around it moves.
 *
 * @param words what the place can say besides [showing].
 * @param showing what it says now. Nothing while empty, the place stays.
 * @param working the one with a spinner before it.
 * @param icon 18 dp, stands before every other word and gives way to the spinner. Icon and word lie
 *   in the place as one.
 */
@Composable
internal fun ChangingWords(
    words: List<String>,
    showing: String,
    modifier: Modifier = Modifier,
    working: String? = null,
    style: TextStyle = LocalTextStyle.current,
    contentAlignment: Alignment = Alignment.Center,
    icon: ImageVector? = null,
) {
    Box(modifier = modifier, contentAlignment = contentAlignment) {
        (words + listOfNotNull(working)).distinct().filter { it != showing }.forEach { word ->
            Words(word, spinner = word == working, icon, style, hidden = true)
        }
        Words(showing, spinner = showing == working, icon, style, hidden = false)
    }
}

@Composable
private fun Words(text: String, spinner: Boolean, icon: ImageVector?, style: TextStyle, hidden: Boolean) {
    Row(
        modifier = if (hidden) Modifier.alpha(0f).clearAndSetSemantics {} else Modifier,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        when {
            // A hidden spinner would keep the screen drawing.
            spinner && hidden -> Spacer(Modifier.size(18.dp))
            spinner -> CircularProgressIndicator(
                color = LocalContentColor.current,
                strokeWidth = 2.dp,
                modifier = Modifier.size(18.dp),
            )
            icon != null -> Icon(icon, contentDescription = null, Modifier.size(18.dp))
        }
        Text(text = text, style = style)
    }
}
