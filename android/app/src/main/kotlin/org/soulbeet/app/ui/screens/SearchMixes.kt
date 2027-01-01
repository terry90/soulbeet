package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.PlayButton
import org.soulbeet.app.ui.components.PlaySize
import org.soulbeet.app.ui.components.playName
import org.soulbeet.app.ui.localizedMixTitle

private const val MIXES_SHOWN = 6

internal fun searchMixes(mixes: List<ContextualMixUi>): List<ContextualMixUi> =
    mixes.filter { it.trackCount > 0 }.take(MIXES_SHOWN)

/** The mixes of the listener: the name opens one, the disc plays it. */
@Composable
internal fun SearchMixes(
    mixes: List<ContextualMixUi>,
    onOpenMix: (ContextualMixUi) -> Unit,
    onPlayMix: (ContextualMixUi) -> Unit,
    isPlaying: (ContextualMixUi) -> Boolean,
) {
    Column(Modifier.fillMaxWidth()) {
        Text(
            stringResource(R.string.android_search_your_mixes),
            style = LocalSoulbeetTypography.current.titleMd,
            color = LocalSoulbeetColors.current.textPrimary,
            modifier = Modifier.padding(bottom = 12.dp).semantics { heading() },
        )
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            mixes.forEach { mix -> SearchMixRow(mix, isPlaying(mix), { onOpenMix(mix) }, { onPlayMix(mix) }) }
        }
    }
}

@Composable
private fun SearchMixRow(mix: ContextualMixUi, isPlaying: Boolean, onOpen: () -> Unit, onPlay: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val title = mix.localizedMixTitle()
    Surface(
        onClick = onOpen,
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth().testTag("SearchMix"),
    ) {
        // The disc is 36 of its 48 wide, so its edge stands 14 from the card.
        Row(
            Modifier.heightIn(min = 64.dp).padding(start = 14.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                Text(
                    title,
                    style = type.body.copy(fontSize = 14.sp, fontWeight = FontWeight.SemiBold, lineHeight = 20.sp),
                    color = colors.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    pluralStringResource(R.plurals.vibe_modal_song_count, mix.trackCount, mix.trackCount),
                    style = type.bodySm.copy(fontSize = 12.sp, lineHeight = 16.sp),
                    color = colors.textMuted,
                )
            }
            PlayButton(playName(title, isPlaying), PlaySize.ITEM, onPlay, isPlaying = isPlaying)
        }
    }
}
