package org.soulbeet.app.ui.components

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.R
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes

internal enum class ListStatusTone {
    /** What the list holds. */
    QUIET,

    /** An answer is on its way, with a spinner before the text. */
    BUSY,

    /** Something failed, and the list below is still there to look at. */
    WARNING,
}

/** What a [ListStatus] shows, and what TalkBack reads where that is longer. */
internal data class ListStatusText(val shown: String, val spoken: String = shown) {
    companion object {
        /** A sentence around something typed, which ends in dots where it would take a third line. */
        @Composable
        fun quoting(typed: String, sentence: @Composable (String) -> String): ListStatusText {
            val room = if (LocalConfiguration.current.screenWidthDp < 600) 14 else 32
            return ListStatusText(sentence(typed.shortenedTo(room)), sentence(typed))
        }
    }
}

internal fun String.shortenedTo(letters: Int): String {
    if (codePointCount(0, length) <= letters) return this
    return substring(0, offsetByCodePoints(0, letters)).trimEnd() + "…"
}

/**
 * The line between the tools of a list and the list. It is always there and always as high, also
 * with nothing to say or only one line, so the list below stays where it is.
 *
 * @param onRetry tries again what failed. Its word ends where the line ends.
 * @param saidBelow the place of the list says the same, and one of them is enough for TalkBack.
 */
@Composable
internal fun ListStatus(
    text: ListStatusText?,
    modifier: Modifier = Modifier,
    tone: ListStatusTone = ListStatusTone.QUIET,
    onRetry: (() -> Unit)? = null,
    saidBelow: Boolean = false,
) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val twoLines = remember(measurer, density, style) {
        with(density) { measurer.measure("\n", style).size.height.toDp() }
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = maxOf(48.dp, twoLines)),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (tone == ListStatusTone.BUSY) {
            CircularProgressIndicator(
                color = colors.textPrimary,
                strokeWidth = 2.dp,
                modifier = Modifier.size(16.dp),
            )
            Spacer(Modifier.width(8.dp))
        }
        Text(
            text = text?.shown.orEmpty(),
            style = style,
            color = when (tone) {
                ListStatusTone.QUIET -> colors.textSecondary
                ListStatusTone.BUSY -> colors.textPrimary
                ListStatusTone.WARNING -> colors.gold
            },
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier
                .weight(1f)
                .semantics {
                    text?.let { contentDescription = it.spoken }
                    // Every letter typed starts a search. Only what came of it is worth reading out.
                    if (tone != ListStatusTone.BUSY && !saidBelow) liveRegion = LiveRegionMode.Polite
                },
        )
        if (onRetry != null) {
            Box(
                contentAlignment = Alignment.Center,
                modifier = Modifier
                    .padding(start = 8.dp)
                    .reachesOver(end = 12.dp)
                    .heightIn(min = 48.dp)
                    .clip(SoulbeetShapes.full)
                    .clickable(role = Role.Button, onClick = onRetry)
                    .padding(horizontal = 12.dp),
            ) {
                Text(
                    text = stringResource(R.string.modal_retry),
                    style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.textPrimary,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }
    }
}
