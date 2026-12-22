package org.soulbeet.app.ui.screens

import androidx.annotation.PluralsRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import java.text.NumberFormat
import java.util.Locale
import org.soulbeet.app.R
import org.soulbeet.app.data.MOOD_PLAY_LIMIT
import org.soulbeet.app.data.MoodStage
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.ui.components.ChangingWords

/** The one main button of the bar. */
internal sealed interface MoodAction {
    data class Play(val ready: Boolean, val starting: Boolean) : MoodAction
    data object Retry : MoodAction
    data object Reset : MoodAction

    /** Nothing helps right now. */
    data object None : MoodAction
}

internal fun moodActionFor(stage: MoodStage, online: Boolean, starting: Boolean): MoodAction = when {
    starting -> MoodAction.Play(ready = false, starting = true)
    stage is MoodStage.Match -> MoodAction.Play(ready = true, starting = false)
    stage is MoodStage.Updating -> MoodAction.Play(ready = false, starting = false)
    stage is MoodStage.NoMatch -> MoodAction.Reset
    online && (stage is MoodStage.FirstFailed || stage is MoodStage.Stale) -> MoodAction.Retry
    else -> MoodAction.None
}

@Composable
private fun countedSongs(@PluralsRes words: Int, count: Int): String =
    pluralStringResource(words, count, NumberFormat.getIntegerInstance(Locale.getDefault()).format(count))

@Composable
private fun moodWords(stage: MoodStage): Pair<String, String> = when (stage) {
    MoodStage.Checking -> stringResource(R.string.vibe_mood_checking_library) to ""
    MoodStage.FirstFailed ->
        stringResource(R.string.vibe_mood_load_failed) to stringResource(R.string.vibe_mood_check_connection)
    is MoodStage.Updating -> stringResource(R.string.vibe_mood_updating_short) to
        countedSongs(R.plurals.vibe_mood_last_preview, stage.last)
    is MoodStage.Stale ->
        stringResource(R.string.vibe_mood_changes_kept) to stringResource(R.string.vibe_mood_preview_failed_short)
    is MoodStage.Match -> countedSongs(R.plurals.vibe_mood_songs_match, stage.count) to
        if (stage.count > MOOD_PLAY_LIMIT) {
            stringResource(R.string.vibe_mood_plays_up_to, MOOD_PLAY_LIMIT)
        } else {
            stringResource(R.string.vibe_mood_plays_all)
        }
    MoodStage.NoMatch ->
        stringResource(R.string.vibe_mood_no_match) to stringResource(R.string.vibe_mood_widen_short)
}

/** What the filters match and what can be done with it, above the mini player. */
@Composable
internal fun MoodBar(
    stage: MoodStage,
    online: Boolean,
    starting: Boolean,
    editing: Boolean,
    onPlay: () -> Unit,
    onRetry: () -> Unit,
    onReset: () -> Unit,
    onSave: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val action = moodActionFor(stage, online, starting)
    val (title, line) = moodWords(stage)
    val titleStyle = type.titleMd.copy(
        fontWeight = FontWeight.Bold,
        fontSize = 17.sp,
        lineHeight = 22.sp,
        letterSpacing = 0.em,
    )
    val warns = stage is MoodStage.FirstFailed || stage is MoodStage.Stale
    val busy = stage is MoodStage.Checking || stage is MoodStage.Updating
    Column(
        Modifier
            .fillMaxWidth()
            .drawBehind {
                // Also behind the round corners of the player below.
                drawRect(colors.surfaceHigh, size = size.copy(height = size.height + 26.dp.toPx()))
            }
            .testTag("MoodBar"),
    ) {
        HorizontalDivider(color = colors.borderDefault)
        BoxWithConstraints(modifier) {
            val room = pillRoom(action, titleStyle, maxWidth)
            Row(
                Modifier.fillMaxWidth().heightIn(min = 71.dp).padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Column(
                    Modifier.weight(1f).semantics(mergeDescendants = true) {
                        if (!busy) liveRegion = LiveRegionMode.Polite
                    },
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            title,
                            style = titleStyle,
                            color = if (warns) colors.gold else colors.textPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (busy) {
                            CircularProgressIndicator(
                                color = colors.accentText,
                                strokeWidth = 1.5.dp,
                                modifier = Modifier.padding(start = 8.dp).size(14.dp),
                            )
                        }
                    }
                    // Also without words, so the title stays on its line.
                    Text(
                        line,
                        style = type.bodySm.copy(lineHeight = 17.sp),
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                when (action) {
                    is MoodAction.Play -> {
                        SaveMixButton(editing, ready = stage.playable && !starting, onSave)
                        PlayMixButton(action, withWords = room, onPlay)
                    }
                    MoodAction.Retry -> RecoverButton(stringResource(R.string.vibe_mood_retry), room, onRetry)
                    MoodAction.Reset -> RecoverButton(stringResource(R.string.vibe_mood_reset_filters), room, onReset)
                    MoodAction.None -> Unit
                }
            }
        }
    }
}

private fun TextMeasurer.width(words: String, style: TextStyle): Int = measure(words, style).size.width

@Composable
private fun pillStyle(): TextStyle = LocalSoulbeetTypography.current.body.copy(
    fontWeight = FontWeight.Bold,
    lineHeight = 20.sp,
)

/** Whether the main button has room for its words. The same in every state that shows it. */
@Composable
private fun pillRoom(action: MoodAction, titleStyle: TextStyle, width: Dp): Boolean {
    val measurer = rememberTextMeasurer()
    val style = pillStyle()
    val plays = action is MoodAction.Play
    val labels = if (plays) {
        listOf(stringResource(R.string.vibe_mood_play_mix), stringResource(R.string.vibe_mood_starting))
    } else {
        listOf(stringResource(R.string.vibe_mood_retry), stringResource(R.string.vibe_mood_reset_filters))
    }
    val titles = if (plays) {
        listOf(countedSongs(R.plurals.vibe_mood_songs_match, 142))
    } else {
        listOf(stringResource(R.string.vibe_mood_no_match), stringResource(R.string.vibe_mood_changes_kept))
    }
    val density = LocalDensity.current
    val needed = remember(labels, titles, density, style, titleStyle) {
        with(density) {
            val pill = labels.maxOf { measurer.width(it, style) }.toDp() + 56.dp
            val title = titles.maxOf { measurer.width(it, titleStyle) }.toDp()
            // Beside a recovery the title may take two lines.
            if (plays) 32.dp + title + 8.dp + 48.dp + 8.dp + pill else 32.dp + title / 2 + 17.dp + 8.dp + pill
        }
    }
    return width >= needed
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SaveMixButton(editing: Boolean, ready: Boolean, onSave: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val name = stringResource(if (editing) R.string.vibe_mood_update_living_mix else R.string.vibe_mood_save_living_mix)
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(name) } },
        state = rememberTooltipState(),
    ) {
        Surface(
            onClick = onSave,
            enabled = ready,
            shape = CircleShape,
            color = colors.surfaceHighest,
            modifier = Modifier.size(48.dp).testTag("MoodSave").semantics { contentDescription = name },
        ) {
            Box(contentAlignment = Alignment.Center) {
                Icon(
                    Icons.AutoMirrored.Filled.PlaylistAdd,
                    contentDescription = null,
                    tint = if (ready) colors.textPrimary else colors.textDisabled,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}

@Composable
private fun PlayMixButton(action: MoodAction.Play, withWords: Boolean, onPlay: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val lit = action.ready || action.starting
    val ink = if (lit) colors.leafInk else colors.textMuted
    val play = stringResource(R.string.vibe_mood_play_mix)
    val starting = stringResource(R.string.vibe_mood_starting)
    PillButton(
        name = if (action.starting) starting else play,
        words = listOf(play, starting).takeIf { withWords },
        enabled = lit,
        color = if (lit) colors.leafSolid else colors.surfaceHighest,
        ink = ink,
        onClick = { if (action.ready) onPlay() },
    ) {
        if (action.starting) {
            CircularProgressIndicator(color = ink, strokeWidth = 2.dp, modifier = Modifier.size(16.dp))
        } else {
            PillIcon(Icons.Filled.PlayArrow, 21.dp, ink, withWords)
        }
    }
}

@Composable
private fun RecoverButton(name: String, withWords: Boolean, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    PillButton(
        name = name,
        words = listOf(name).takeIf { withWords },
        enabled = true,
        color = colors.surfaceHigh,
        ink = colors.textPrimary,
        border = BorderStroke(1.dp, colors.borderDefault),
        onClick = onClick,
    ) { PillIcon(Icons.Filled.Refresh, 18.dp, colors.textPrimary, withWords) }
}

@Composable
private fun PillIcon(icon: ImageVector, size: Dp, ink: Color, withWords: Boolean) {
    // These icons leave a rim around their drawing, which may reach over their room of 16.
    Box(Modifier.size(16.dp), contentAlignment = Alignment.Center) {
        Icon(icon, contentDescription = null, tint = ink, modifier = Modifier.requiredSize(if (withWords) size else size + 3.dp))
    }
}

/** [words] is all the button can say, or null where only its icon has room. It says [name]. */
@Composable
private fun PillButton(
    name: String,
    words: List<String>?,
    enabled: Boolean,
    color: Color,
    ink: Color,
    onClick: () -> Unit,
    border: BorderStroke? = null,
    icon: @Composable () -> Unit,
) {
    Surface(
        onClick = onClick,
        enabled = enabled,
        shape = CircleShape,
        color = color,
        contentColor = ink,
        border = border,
        modifier = Modifier
            .heightIn(min = 48.dp)
            .widthIn(min = 48.dp)
            .testTag("MoodMain")
            .semantics { contentDescription = name },
    ) {
        Row(
            Modifier.padding(horizontal = if (words == null) 0.dp else 16.dp).clearAndSetSemantics {},
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
        ) {
            icon()
            if (words != null) {
                ChangingWords(words, name, style = pillStyle(), contentAlignment = Alignment.CenterStart)
            }
        }
    }
}
