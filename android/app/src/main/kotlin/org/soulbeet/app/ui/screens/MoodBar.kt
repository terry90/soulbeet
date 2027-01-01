package org.soulbeet.app.ui.screens

import androidx.annotation.PluralsRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.PlaylistAdd
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.Language
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import java.text.NumberFormat
import java.util.Locale
import org.soulbeet.app.R
import org.soulbeet.app.data.AudioAnalysisTierUi
import org.soulbeet.app.data.MOOD_PLAY_LIMIT
import org.soulbeet.app.data.MoodStage
import org.soulbeet.app.data.NoAnswer
import org.soulbeet.app.data.StartingMood
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.ui.components.ChangingWords
import org.soulbeet.app.ui.components.PlaySign
import org.soulbeet.app.ui.components.PlaySignIcon
import org.soulbeet.app.ui.components.PlayTriangle
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.SWITCHED_OFF
import org.soulbeet.media.R as MediaR

/** The one main button of the bar. */
internal sealed interface MoodAction {
    data class Play(val ready: Boolean, val starting: Boolean) : MoodAction
    data object Retry : MoodAction
    data object Reset : MoodAction
    data object GoOnline : MoodAction

    /** The first answer is on its way. What stood here before stays, held back, except Play mix. */
    data object Wait : MoodAction

    /** Nothing on this page helps. */
    data object None : MoodAction
}

/** [starting] is about a mix that was started with this button. */
internal fun moodActionFor(stage: MoodStage, starting: Boolean): MoodAction = when {
    starting -> MoodAction.Play(ready = false, starting = true)
    stage is MoodStage.Match -> MoodAction.Play(ready = true, starting = false)
    stage is MoodStage.Updating -> MoodAction.Play(ready = false, starting = false)
    stage is MoodStage.NoMatch -> MoodAction.Reset
    stage is MoodStage.EmptyLibrary -> MoodAction.Retry
    else -> when (stage.trouble) {
        null -> MoodAction.Wait
        NoAnswer.FAILED, NoAnswer.SIGNED_OUT -> MoodAction.Retry
        NoAnswer.OFFLINE_ONLY -> MoodAction.GoOnline
        NoAnswer.NO_SERVER -> MoodAction.None
    }
}

private data class MoodWords(
    val title: String,
    val line: String = "",
    val warns: Boolean = false,
    val busy: Boolean = false,
    val offline: Boolean = false,
)

private fun counted(count: Int): String = NumberFormat.getIntegerInstance(Locale.getDefault()).format(count)

@Composable
private fun countedSongs(@PluralsRes words: Int, count: Int): String =
    pluralStringResource(words, count, counted(count))

@Composable
private fun moodWords(stage: MoodStage, tier: AudioAnalysisTierUi?): MoodWords = when (stage) {
    MoodStage.Checking -> MoodWords(stringResource(R.string.vibe_mood_checking_library), busy = true)
    is MoodStage.FirstFailed -> wordsWithoutAnswer(
        stage.why,
        stringResource(R.string.vibe_mood_load_failed),
        stringResource(R.string.vibe_mood_check_connection),
    )
    is MoodStage.Updating -> MoodWords(
        stringResource(R.string.vibe_mood_updating_short),
        // Nothing matched before, which is no help now.
        if (stage.last == 0) "" else stringResource(R.string.vibe_mood_last_count, counted(stage.last)),
        busy = true,
    )
    is MoodStage.Stale -> wordsWithoutAnswer(
        stage.why,
        stringResource(R.string.vibe_mood_changes_kept),
        stringResource(R.string.vibe_mood_preview_failed_short),
    )
    is MoodStage.Match -> MoodWords(
        countedSongs(R.plurals.vibe_mood_songs_match, stage.count),
        when {
            stage.count == 1 -> ""
            stage.count > MOOD_PLAY_LIMIT -> stringResource(R.string.vibe_mood_plays_up_to, MOOD_PLAY_LIMIT)
            else -> stringResource(R.string.vibe_mood_plays_all)
        },
    )
    MoodStage.NoMatch -> MoodWords(
        stringResource(R.string.vibe_mood_no_match),
        stringResource(
            if (tier == AudioAnalysisTierUi.LIBRARY_ONLY) R.string.vibe_mood_loosen_short else R.string.vibe_mood_widen_short,
        ),
    )
    MoodStage.EmptyLibrary -> MoodWords(
        stringResource(R.string.vibe_mood_empty_library),
        stringResource(R.string.vibe_mood_fill_library_short),
    )
}

/** [failed] and [failedLine] are for a failure, which has words of its own on every occasion. */
@Composable
private fun wordsWithoutAnswer(why: NoAnswer, failed: String, failedLine: String): MoodWords = when (why) {
    NoAnswer.FAILED -> MoodWords(failed, failedLine, warns = true)
    NoAnswer.SIGNED_OUT -> MoodWords(stringResource(R.string.errors_session_expired), warns = true)
    NoAnswer.OFFLINE_ONLY -> MoodWords(
        stringResource(R.string.android_common_offline_only_mode),
        stringResource(R.string.vibe_mood_offline_line),
        offline = true,
    )
    NoAnswer.NO_SERVER -> MoodWords(
        stringResource(R.string.activity_shares_no_server),
        stringResource(R.string.vibe_mood_connect_in_settings),
    )
}

/** What the filters match and what can be done with it, above the mini player. */
@Composable
internal fun MoodBar(
    stage: MoodStage,
    librarySongs: Int?,
    tier: AudioAnalysisTierUi?,
    starting: StartingMood?,
    editing: Boolean,
    onPlay: () -> Unit,
    onRetry: () -> Unit,
    onReset: () -> Unit,
    onGoOnline: () -> Unit,
    onSave: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalSoulbeetColors.current
    val words = moodWords(stage, tier)
    val stood = remember { StandingAction() }
    val held = !stood.take(moodActionFor(stage, starting = starting != null && starting.card == null))
    val action = stood.action
    // Play mix comes where Reset filters and Retry stood, and Save where the wider ones began.
    val place = remember { PressPlace() }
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
            val room = barRoom(maxWidth, librarySongs)
            Row(
                Modifier.fillMaxWidth().heightIn(min = room.height).padding(horizontal = 16.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                MoodWordsColumn(words, room.textSize, Modifier.weight(1f))
                val withWords = room.pills.getValue(action.kind())
                val press = { pressed: () -> Unit -> { if (place.press() && !held) pressed() } }
                when (action) {
                    is MoodAction.Play -> {
                        SaveMixButton(editing, ready = stage.playable && starting == null, press(onSave))
                        PlayMixButton(action, withWords, press { if (action.ready) onPlay() })
                    }
                    MoodAction.Retry ->
                        RecoverButton(stringResource(R.string.vibe_mood_retry), Icons.Filled.Refresh, withWords, held, press(onRetry))
                    MoodAction.Reset -> RecoverButton(
                        stringResource(R.string.vibe_mood_reset_filters), Icons.Filled.Refresh, withWords, held, press(onReset),
                    )
                    MoodAction.GoOnline -> RecoverButton(
                        stringResource(MediaR.string.player_go_online), Icons.Outlined.Language, withWords, held, press(onGoOnline),
                    )
                    MoodAction.Wait, MoodAction.None -> Unit
                }
            }
        }
    }
}

/** The button that is there. While the first answer is on its way, the one that stood there before. */
private class StandingAction {
    var action: MoodAction = MoodAction.None
        private set

    fun take(asked: MoodAction): Boolean {
        if (asked == MoodAction.Wait) {
            if (action is MoodAction.Play) action = MoodAction.None
            return false
        }
        action = asked
        return true
    }
}

@Composable
private fun titleStyle(): TextStyle = LocalSoulbeetTypography.current.titleMd.copy(
    fontWeight = FontWeight.Bold,
    fontSize = 17.sp,
    lineHeight = 22.sp,
    letterSpacing = 0.em,
)

@Composable
private fun lineStyle(): TextStyle = LocalSoulbeetTypography.current.bodySm.copy(lineHeight = 17.sp)

@Composable
private fun pillStyle(): TextStyle = LocalSoulbeetTypography.current.body.copy(
    fontWeight = FontWeight.Bold,
    lineHeight = 20.sp,
)

private fun TextStyle.sized(part: Float): TextStyle = copy(fontSize = fontSize * part, lineHeight = lineHeight * part)

/** The cloud and its gap, or the spinner and its gap. */
private val BesideTitle = 24.dp

private fun MoodWords.besideTitle(): Dp = if (busy || offline) BesideTitle else 0.dp

@Composable
private fun MoodWordsColumn(words: MoodWords, size: Float, modifier: Modifier) {
    val colors = LocalSoulbeetColors.current
    Column(
        modifier.semantics(mergeDescendants = true) {
            if (!words.busy) liveRegion = LiveRegionMode.Polite
        },
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            if (words.offline) {
                Icon(
                    Icons.Outlined.CloudOff,
                    contentDescription = null,
                    tint = colors.textSecondary,
                    modifier = Modifier.padding(end = 6.dp).size(18.dp),
                )
            }
            Text(
                words.title,
                style = titleStyle().sized(size),
                color = if (words.warns) colors.gold else colors.textPrimary,
                modifier = Modifier.weight(1f, fill = false),
            )
            if (words.busy) {
                CircularProgressIndicator(
                    color = colors.accentText,
                    strokeWidth = 1.5.dp,
                    modifier = Modifier.padding(start = 8.dp).size(14.dp),
                )
            }
        }
        // Also without words, so a count stays on its line. Only a warning can say it all in its title.
        if (words.line.isNotEmpty() || !words.warns) {
            Text(words.line, style = lineStyle().sized(size), color = colors.textSecondary)
        }
    }
}

/** The buttons that share one width, whatever they say. */
private enum class PillKind { PLAY, RETRY, RESET, GO_ONLINE, NONE }

private fun MoodAction.kind(): PillKind = when (this) {
    is MoodAction.Play -> PillKind.PLAY
    MoodAction.Retry -> PillKind.RETRY
    MoodAction.Reset -> PillKind.RESET
    MoodAction.GoOnline -> PillKind.GO_ONLINE
    MoodAction.Wait, MoodAction.None -> PillKind.NONE
}

/** Everything the bar can say beside [button], and what that button can say. */
private data class PillWords(val button: List<String>, val beside: List<MoodWords>)

/**
 * The widest numbers with as many digits as the library has songs, for both endings of the word
 * after them. A library counts as one of thousands until its size is known.
 */
private fun countsLike(librarySongs: Int?): List<Int> {
    val many = when (librarySongs ?: 2_384) {
        in 0..999 -> 400
        in 1_000..9_999 -> 4_000
        in 10_000..99_999 -> 40_000
        else -> 400_000
    }
    return listOf(many, many + 4)
}

@Composable
private fun everyWord(librarySongs: Int?): Map<PillKind, PillWords> {
    val full = AudioAnalysisTierUi.FULL_AUDIO
    val like = countsLike(librarySongs)
    return mapOf(
        PillKind.PLAY to PillWords(
            listOf(stringResource(R.string.vibe_mood_play_mix), stringResource(R.string.vibe_mood_starting)),
            (listOf(42) + like).map { moodWords(MoodStage.Match(it, it), full) } + moodWords(MoodStage.Updating(like.first()), full),
        ),
        PillKind.RETRY to PillWords(
            listOf(stringResource(R.string.vibe_mood_retry)),
            listOf(
                MoodStage.FirstFailed(NoAnswer.FAILED),
                MoodStage.FirstFailed(NoAnswer.SIGNED_OUT),
                MoodStage.Stale(142, NoAnswer.FAILED),
                MoodStage.EmptyLibrary,
            ).map { moodWords(it, full) },
        ),
        PillKind.RESET to PillWords(
            listOf(stringResource(R.string.vibe_mood_reset_filters)),
            listOf(full, AudioAnalysisTierUi.LIBRARY_ONLY).map { moodWords(MoodStage.NoMatch, it) },
        ),
        PillKind.GO_ONLINE to PillWords(
            listOf(stringResource(MediaR.string.player_go_online)),
            listOf(moodWords(MoodStage.FirstFailed(NoAnswer.OFFLINE_ONLY), full)),
        ),
        PillKind.NONE to PillWords(
            emptyList(),
            listOf(MoodStage.Checking, MoodStage.FirstFailed(NoAnswer.NO_SERVER)).map { moodWords(it, full) },
        ),
    )
}

/**
 * Which buttons have room for their words, how high the bar is in its highest state, and the part
 * of its size that the text keeps.
 */
private data class BarRoom(val pills: Map<PillKind, Boolean>, val height: Dp, val textSize: Float)

/**
 * It depends on the language, the width and the size of the library alone, so nothing changes shape
 * whatever matches. No count is longer than the library.
 */
@Composable
private fun barRoom(width: Dp, librarySongs: Int?): BarRoom {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val every = everyWord(librarySongs)
    val styles = Triple(titleStyle(), lineStyle(), pillStyle())
    return remember(every, density, width, styles) { measuredRoom(every, width, density, measurer, styles) }
}

private fun measuredRoom(
    every: Map<PillKind, PillWords>,
    width: Dp,
    density: Density,
    measurer: TextMeasurer,
    styles: Triple<TextStyle, TextStyle, TextStyle>,
): BarRoom = with(density) {
    val (title, line, pill) = styles
    val pills = mutableMapOf<PillKind, Boolean>()
    val spoken = every.flatMap { (kind, words) ->
        val save = if (kind == PillKind.PLAY) 48.dp + 8.dp else 0.dp
        val beside = width - 32.dp - save - if (words.button.isEmpty()) 0.dp else 8.dp
        val button = words.button.maxOfOrNull { measurer.width(it, pill).toDp() + 58.dp } ?: 0.dp
        val fits = words.beside.all { said ->
            // Beside Play mix the count stays on one line, elsewhere a title may take two.
            val titleWidth = if (kind == PillKind.PLAY) measurer.width(said.title, title) else measurer.twoLineWidth(said.title, title)
            maxOf(titleWidth.toDp() + said.besideTitle(), measurer.width(said.line, line).toDp()) <= beside - button
        }
        pills[kind] = fits
        val left = beside - if (fits) button else if (words.button.isEmpty()) 0.dp else 48.dp
        words.beside.map { it to left.coerceAtLeast(1.dp) }
    }
    // The largest text on a small phone has no room for the longest word, so all of it gives way a little.
    val textSize = generateSequence(1f) { it - 0.04f }.first { part ->
        part < 0.6f || spoken.all { (said, left) ->
            measurer.widestWord(said.title, title.sized(part)).toDp() <= left - said.besideTitle() &&
                measurer.widestWord(said.line, line.sized(part)).toDp() <= left
        }
    }
    val highest = spoken.maxOf { (said, left) ->
        measurer.height(said.title, title.sized(textSize), (left - said.besideTitle()).roundToPx()) +
            measurer.height(said.line, line.sized(textSize), left.roundToPx())
    }
    BarRoom(pills, maxOf(71.dp, highest.toDp() + 10.dp), textSize)
}

private fun TextMeasurer.width(words: String, style: TextStyle): Int = measure(words, style).size.width

private fun TextMeasurer.widestWord(words: String, style: TextStyle): Int =
    words.split(' ').maxOf { width(it, style) }

private fun TextMeasurer.height(words: String, style: TextStyle, width: Int): Int =
    measure(words, style, constraints = Constraints(maxWidth = width.coerceAtLeast(1))).size.height

/** The narrowest place that takes [words] in two lines. */
private fun TextMeasurer.twoLineWidth(words: String, style: TextStyle): Int =
    words.indices.filter { words[it] == ' ' }
        .minOfOrNull { maxOf(width(words.take(it), style), width(words.drop(it + 1), style)) }
        ?: width(words, style)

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
private fun PlayMixButton(action: MoodAction.Play, withWords: Boolean, onPress: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val lit = action.ready || action.starting
    val play = stringResource(R.string.vibe_mood_play_mix)
    val starting = stringResource(R.string.vibe_mood_starting)
    PillButton(
        name = if (action.starting) starting else play,
        words = listOf(play),
        working = starting,
        icon = PlayTriangle,
        withWords = withWords,
        enabled = lit,
        color = colors.leafSolid,
        ink = colors.leafInk,
        onClick = onPress,
        modifier = Modifier.alpha(if (lit) 1f else SWITCHED_OFF),
    )
}

@Composable
private fun RecoverButton(name: String, icon: ImageVector, withWords: Boolean, held: Boolean, onPress: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    PillButton(
        name = name,
        icon = icon,
        withWords = withWords,
        enabled = !held,
        color = colors.surfaceHigh,
        ink = colors.textPrimary,
        border = BorderStroke(1.dp, colors.borderDefault),
        onClick = onPress,
        modifier = Modifier.alpha(if (held) 0.5f else 1f),
    )
}

/** Says [name], with its icon alone where the words have no room. [words] and [working] are what else it can say. */
@Composable
private fun PillButton(
    name: String,
    icon: ImageVector,
    withWords: Boolean,
    color: Color,
    ink: Color,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    words: List<String> = emptyList(),
    working: String? = null,
    enabled: Boolean = true,
    border: BorderStroke? = null,
) {
    Box(
        modifier
            .heightIn(min = 48.dp)
            .widthIn(min = 48.dp)
            .testTag("MoodMain")
            .semantics {
                contentDescription = name
                if (!enabled) disabled()
            }
            .clip(CircleShape)
            .background(color)
            .then(if (border == null) Modifier else Modifier.border(border, CircleShape))
            // Also takes a press while it can do nothing: the next one there must not follow too soon.
            .clickable(
                interactionSource = null,
                indication = if (enabled) LocalIndication.current else null,
                role = Role.Button,
                onClick = onClick,
            )
            .padding(horizontal = if (withWords) 16.dp else 0.dp),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
            CompositionLocalProvider(LocalContentColor provides ink) {
                when {
                    withWords -> ChangingWords(words, name, working = working, style = pillStyle(), icon = icon)
                    name == working ->
                        CircularProgressIndicator(color = ink, strokeWidth = 2.dp, modifier = Modifier.size(18.dp))
                    icon == PlayTriangle -> PlaySignIcon(PlaySign.PLAY, 20.dp, ink)
                    else -> Icon(icon, contentDescription = null, modifier = Modifier.size(20.dp))
                }
            }
        }
    }
}
