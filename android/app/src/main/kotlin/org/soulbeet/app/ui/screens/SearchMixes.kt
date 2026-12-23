package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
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
import org.soulbeet.app.ui.localizedMixTitle

private const val MIXES_SHOWN = 6

internal fun searchMixes(mixes: List<ContextualMixUi>): List<ContextualMixUi> =
    mixes.filter { it.trackCount > 0 }.take(MIXES_SHOWN)

/** The mixes of the listener: the name opens one, the triangle starts it. */
@Composable
internal fun SearchMixes(
    mixes: List<ContextualMixUi>,
    onOpenMix: (ContextualMixUi) -> Unit,
    onPlayMix: (ContextualMixUi) -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        Text(
            stringResource(R.string.android_search_your_mixes),
            style = LocalSoulbeetTypography.current.titleMd,
            color = LocalSoulbeetColors.current.textPrimary,
            modifier = Modifier.padding(bottom = 12.dp).semantics { heading() },
        )
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            mixes.forEach { mix -> SearchMixRow(mix, { onOpenMix(mix) }, { onPlayMix(mix) }) }
        }
    }
}

@Composable
private fun SearchMixRow(mix: ContextualMixUi, onOpen: () -> Unit, onPlay: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val title = mix.localizedMixTitle()
    val playName = stringResource(R.string.vibe_mood_play_title, title)
    Surface(
        onClick = onOpen,
        color = colors.surface,
        shape = SoulbeetShapes.md,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = Modifier.fillMaxWidth().testTag("SearchMix"),
    ) {
        // The circle is 40 of its 48 wide, so its edge stands 14 from the card.
        Row(
            Modifier.heightIn(min = 64.dp).padding(start = 14.dp, end = 10.dp),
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
            Box(
                Modifier
                    .size(48.dp)
                    .clip(CircleShape)
                    .clickable(role = Role.Button, onClick = onPlay)
                    .semantics { contentDescription = playName },
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(40.dp).background(colors.canvas, CircleShape), contentAlignment = Alignment.Center) {
                    Icon(
                        Icons.Filled.PlayArrow,
                        contentDescription = null,
                        tint = colors.textPrimary,
                        modifier = Modifier.size(20.dp),
                    )
                }
            }
        }
    }
}
