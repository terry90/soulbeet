package org.soulbeet.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.SkipNext
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Text
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.material3.ripple
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.offset
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import org.soulbeet.app.DecisionOff
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.LocalDecisionsOff
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.R
import org.soulbeet.app.SongDecision
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.media.SongDecisionLock

/** How long "Kept" stands in the place of Keep. */
private const val KEPT_MS = 2_000L

/** How long Drop takes no press where Next stood before: a listener who skips songs presses there again. */
private const val DROP_AFTER_NEXT_MS = 1_500L

/** A quick answer shows no spinner. */
private const val SAVING_SHOWS_MS = 300L

/** A button that cannot be used now and keeps its place. */
private const val SWITCHED_OFF_ALPHA = 0.42f

/** Fades a button that still takes a press: the answer says why nothing happens. */
internal fun Modifier.switchedOff(off: Boolean): Modifier =
    alpha(if (off) SWITCHED_OFF_ALPHA else 1f).semantics { if (off) disabled() }

private val Gap = 8.dp
private val PillHeight = 36.dp
private val PillSide = 8.dp
private val PillIcon = 16.dp
private val IconToWord = 6.dp
private val PillInsides = PillSide * 2 + PillIcon + IconToWord
private val Circle = 40.dp
private val CircleIcon = 18.dp

/** The sign of Next fills half of its picture: as large as the heart beside it. */
private val NextIcon = 26.dp
private val Target = 48.dp

/** The narrowest place with words is the card on Discover: the margins, its insides, its border. */
private val CardEdges = 62.dp

enum class DecisionSize {
    /** Words over the whole width: Now Playing and the card on Discover. */
    WORDS,

    /** Two circles, Drop and Keep: the player bar and the rows of a list. */
    CIRCLES,
}

/** How the words stand. Chosen for the longest words, so a decision never changes it. */
internal enum class WordForm { BESIDE, BELOW, ICONS }

private enum class Face(val word: Int, val icon: ImageVector, val decision: SongDecision?) {
    DROP(R.string.player_drop, DecisionIcons.Drop, SongDecision.DROP),
    FAVORITE_AND_KEEP(R.string.player_favorite_and_keep, DecisionIcons.Heart, SongDecision.FAVORITE_AND_KEEP),
    KEEP(R.string.player_keep, DecisionIcons.Keep, SongDecision.KEEP),
    KEPT(R.string.player_kept, DecisionIcons.Keep, null),
    REMOVE(R.string.player_remove, DecisionIcons.Remove, SongDecision.REMOVE),
    REMOVE_FROM_MIX(R.string.player_remove_from_mix, DecisionIcons.Remove, SongDecision.REMOVE),
    ADD_TO_LIBRARY(R.string.player_add_to_library, DecisionIcons.AddToLibrary, SongDecision.ADD_TO_LIBRARY),
    FAVORITE(R.string.player_favorite_short, DecisionIcons.Heart, SongDecision.FAVORITE),
    FAVORITED(R.string.player_favorited, DecisionIcons.HeartFilled, SongDecision.FAVORITE),
    RADIO(R.string.player_radio, DecisionIcons.Radio, SongDecision.RADIO),
    NEXT(R.string.android_player_next_cd, Icons.Filled.SkipNext, null),
}

/** Everything a place can ever say, so that it is as wide as the longest from the start. */
private val PlaceWords = listOf(
    listOf(Face.DROP, Face.REMOVE, Face.REMOVE_FROM_MIX),
    listOf(Face.FAVORITE_AND_KEEP, Face.FAVORITE, Face.FAVORITED, Face.ADD_TO_LIBRARY),
    listOf(Face.KEEP, Face.KEPT, Face.RADIO),
)

/** Long words of few songs. They may break inside a pill, so that the others stay beside their icons. */
private val MayBreak = setOf(Face.REMOVE_FROM_MIX, Face.ADD_TO_LIBRARY)

/** What the control remembers of the song it shows. */
private class ShownSong {
    /** The choices stood here for this song. */
    var waited = false
    var kept by mutableStateOf(false)
    var said by mutableStateOf(false)
    val places = List(3) { PressPlace() }
    var hearted by mutableStateOf(false)
}

/**
 * The buttons for a decision about a song, the same in every place: Drop, Favorite & keep and Keep
 * for a Discovery song, and in the same three places Remove, Favorite and Radio for a song of the
 * library. A seasonal song has Remove from mix and Add to library there. As circles it has the heart
 * of any other song.
 *
 * @param keepsRoom holds the width of a Discovery song also for a song of the library, so that Drop
 *   never comes to the place of the button beside it.
 * @param onNext puts Next where Drop stands, for a song that needs none.
 * @param reachesUp what the circles' targets take from the space above instead of the row's own height.
 */
@Composable
fun DiscoveryCurationRow(
    song: DecisionSong,
    size: DecisionSize,
    modifier: Modifier = Modifier,
    off: DecisionOff? = LocalDecisionsOff.current.of(song),
    keepsRoom: Boolean = false,
    onNext: (() -> Unit)? = null,
    reachesUp: Dp = 0.dp,
    /** The heart that is off and Next, where the player bar takes the colour of the cover. */
    quietHeart: Color = LocalSoulbeetColors.current.textSecondary,
    /** In a list that the song can leave with its heart. */
    onHeart: (() -> Unit)? = null,
) {
    val decisions = LocalSongDecisions.current
    val haptics = LocalHapticFeedback.current
    val saving = decisions.running(song)
    val adding = saving == SongDecision.ADD_TO_LIBRARY
    val waiting = song.isDiscovery || saving != null && !adding
    // It stays seasonal until its place in the library is saved.
    val seasonal = size == DecisionSize.WORDS && !waiting && (song.isSeasonal || adding)
    val shown = remember(song.trackId) { ShownSong() }

    // The song under the finger when the press began, also after the next song came.
    val pressedOn = remember { arrayOfNulls<DecisionSong>(1) }
    val before = remember { arrayOfNulls<DecisionSong>(1) }
    val otherKind = remember { SongDecisionLock() }
    val wasNext = remember { SongDecisionLock() }
    val kind = listOf(waiting, seasonal)
    val kindBefore = remember { arrayOf(kind) }
    SideEffect {
        val last = before[0]
        if (last != null && !last.isSameAs(song)) {
            decisions.placeChanged(last, song)
            // Other buttons came with the song, and Drop may stand where the stars were.
            if (kindBefore[0] != kind) {
                otherKind.close()
                if (waiting && onNext != null) wasNext.close(DROP_AFTER_NEXT_MS)
            }
        }
        before[0] = song
        kindBefore[0] = kind
    }
    LaunchedEffect(shown, waiting) {
        if (waiting) {
            shown.waited = true
            shown.kept = false
            shown.said = false
        } else if (shown.kept) {
            delay(KEPT_MS)
            shown.said = true
        }
    }
    // Known in the first frame after the answer, so that Radio never flashes in the place of Keep.
    if (!waiting && shown.waited) {
        shown.waited = false
        shown.kept = decisions.decidedLast(song)
    }
    val justKept = shown.kept && !shown.said && !waiting
    val spins by produceSpinner(saving != null)

    val heart = if (song.isStarred) Face.FAVORITED else Face.FAVORITE
    val faces: List<Face?> = when {
        waiting -> listOf(Face.DROP, Face.FAVORITE_AND_KEEP.takeIf { size == DecisionSize.WORDS }, Face.KEEP)
        seasonal -> listOf(Face.REMOVE_FROM_MIX, Face.ADD_TO_LIBRARY, Face.RADIO)
        size == DecisionSize.WORDS -> listOf(Face.REMOVE, heart, if (justKept) Face.KEPT else Face.RADIO)
        else -> listOf(Face.NEXT.takeIf { onNext != null }, null, if (justKept) Face.KEPT else heart)
    }
    val turning = when (saving) {
        null -> null
        SongDecision.FAVORITE_AND_KEEP, SongDecision.ADD_TO_LIBRARY -> if (size == DecisionSize.WORDS) 1 else 2
        else -> 2
    }

    val pressedSong by rememberUpdatedState(song)
    val remembersPress = Modifier.pointerInput(Unit) {
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
            pressedOn[0] = pressedSong
            // After the buttons had their turn. A touch that slid off says nothing about the next press.
            do { val event = awaitPointerEvent(PointerEventPass.Final) } while (event.changes.any { it.pressed })
            pressedOn[0] = null
        }
    }
    fun press(at: Int, face: Face) {
        val beganOn = pressedOn[0].also { pressedOn[0] = null }
        val ownPress = shown.places[at].press()
        val otherSong = beganOn != null && !beganOn.isSameAs(song)
        if (face == Face.NEXT) {
            if (otherSong || otherKind.isClosed) return
            haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
            onNext?.invoke()
            return
        }
        val decision = face.decision ?: return
        // Radio comes where Kept stood.
        val secondTap = decision == SongDecision.RADIO && !ownPress
        if (off == DecisionOff.LEAVING || saving != null || otherSong || secondTap || otherKind.isClosed) return
        if (face == Face.DROP && wasNext.isClosed) return
        if (!decisions.takes(song, decision)) return
        if (off == DecisionOff.AWAY) return decisions.decide(song, decision)
        val quiet = face == Face.FAVORITE || face == Face.FAVORITED || face == Face.RADIO
        haptics.performHapticFeedback(
            if (quiet) HapticFeedbackType.TextHandleMove else HapticFeedbackType.LongPress,
        )
        if (face == Face.FAVORITE) shown.hearted = true
        if (decision == SongDecision.FAVORITE && onHeart != null) onHeart() else decisions.decide(song, decision)
    }

    @Composable
    fun PlaceAt(
        at: Int,
        look: @Composable (PlaceState) -> Unit,
        target: Modifier = Modifier.size(Target),
        placeModifier: Modifier = Modifier,
    ) {
        val face = faces[at]
        if (face != null) {
            // Also a song that leaves can be skipped.
            val isOff = if (face == Face.NEXT) off == DecisionOff.AWAY else off != null
            Place(
                face = face,
                off = isOff || saving != null || face == Face.KEPT,
                faded = isOff || spins && turning != at,
                spins = spins && turning == at,
                bare = size == DecisionSize.CIRCLES && !waiting,
                quietHeart = quietHeart,
                announces = face == Face.KEPT || face == Face.FAVORITED && shown.hearted,
                onPress = { press(at, face) },
                modifier = placeModifier,
                target = target.testTag("Decision$at"),
                look = look,
            )
        }
    }

    if (size == DecisionSize.CIRCLES) {
        val holdsPlace = waiting || shown.kept || keepsRoom
        // The targets touch, so the circles inside them stand 8 dp apart.
        val row = Modifier.overlapping(top = reachesUp, bottom = 0.dp).then(remembersPress)
        Row(modifier = modifier.then(row), verticalAlignment = Alignment.CenterVertically) {
            if (faces[0] == null && holdsPlace) Spacer(Modifier.size(Target))
            PlaceAt(0, { CircleLook(it, reachesUp) })
            PlaceAt(2, { CircleLook(it, reachesUp) })
        }
        return
    }

    BoxWithConstraints(modifier = modifier.fillMaxWidth().then(remembersPress)) {
        val window = LocalConfiguration.current.screenWidthDp.dp
        val measured = measureWords(minOf(maxWidth, window - CardEdges))
        when (measured.form) {
            WordForm.BESIDE -> {
                val free = (maxWidth - Gap * 2 - measured.widths.reduce(Dp::plus)) / 3
                Row(Modifier.overlapping((Target - PillHeight) / 2), horizontalArrangement = Arrangement.spacedBy(Gap)) {
                    repeat(3) { at ->
                        val room = measured.widths[at] + free - PillInsides
                        PlaceAt(
                            at = at,
                            look = { PillLook(it, measured.broken[it.face]?.takeIf { broken -> broken.whole > room }?.half) },
                            target = Modifier.fillMaxWidth().height(Target),
                            placeModifier = Modifier.width(measured.widths[at] + free),
                        )
                    }
                }
            }
            WordForm.BELOW -> Row(horizontalArrangement = Arrangement.spacedBy(Gap)) {
                repeat(3) { at ->
                    PlaceAt(
                        at = at,
                        look = { BelowLook(it, measured.lines) },
                        target = Modifier.fillMaxWidth().heightIn(min = Target),
                        placeModifier = Modifier.weight(1f),
                    )
                }
            }
            WordForm.ICONS -> Row(Modifier.align(Alignment.Center).overlapping((Target - Circle) / 2)) {
                repeat(3) { at -> PlaceAt(at, { CircleLook(it) }) }
            }
        }
    }
}

/** As high as what can be seen: the targets reach further, over the space above and below. */
internal fun Modifier.overlapping(top: Dp, bottom: Dp = top) = layout { measurable, constraints ->
    val above = top.roundToPx()
    val overlap = above + bottom.roundToPx()
    val row = measurable.measure(constraints.offset(vertical = overlap))
    layout(row.width, row.height - overlap) { row.place(0, -above) }
}

/** True once saving has lasted long enough to be worth showing. */
@Composable
private fun produceSpinner(saving: Boolean) = remember(saving) { mutableStateOf(false) }.also { shows ->
    LaunchedEffect(saving) {
        if (saving) {
            delay(SAVING_SHOWS_MS)
            shows.value = true
        }
    }
}

/** The width of a word in one line and of the wider one of two lines. */
private class BrokenWord(val whole: Dp, val half: Dp)

private class MeasuredWords(val form: WordForm, val widths: List<Dp>, val lines: Int, val broken: Map<Face, BrokenWord>)

/** Measures the longest words of every place. [room] is the narrowest place, so all places agree. */
@Composable
private fun measureWords(room: Dp): MeasuredWords {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val beside = besideStyle()
    val below = belowStyle()
    val words = PlaceWords.map { faces -> faces.associateWith { stringResource(it.word) } }
    return remember(words, room, density, beside, below) {
        with(density) {
            fun wide(text: String, style: TextStyle) = (measurer.measure(text, style, maxLines = 1).size.width + 1).toDp()
            val twoLinesFit = below.lineHeight.toDp() * 2 <= PillHeight - 2.dp
            val broken = words.flatMap { it.entries }.filter { (face, _) -> twoLinesFit && face in MayBreak }.associate { (face, word) ->
                val breaks = word.indices.filter { word[it] == ' ' }
                val halves = breaks.map { maxOf(wide(word.take(it), below), wide(word.drop(it + 1), below)) }
                face to BrokenWord(wide(word, beside), halves.min())
            }
            val widths = words.map { place ->
                place.maxOf { (face, word) -> minOf(wide(word, beside), broken[face]?.half ?: Dp.Infinity) } + PillInsides
            }
            val third = ((room - Gap * 2) / 3).roundToPx()
            val laid = words.flatMap { it.values }.map { word ->
                val fits = word.split(' ').all { measurer.measure(it, below, maxLines = 1).size.width <= third }
                val lines = measurer.measure(word, below, constraints = Constraints(maxWidth = third.coerceAtLeast(1)))
                if (fits) lines.lineCount else Int.MAX_VALUE
            }
            val form = when {
                widths.reduce(Dp::plus) + Gap * 2 <= room -> WordForm.BESIDE
                laid.max() <= 2 -> WordForm.BELOW
                else -> WordForm.ICONS
            }
            MeasuredWords(form, widths, laid.max().coerceAtMost(2), broken)
        }
    }
}

@Composable
private fun besideStyle(): TextStyle = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold)

@Composable
private fun belowStyle(): TextStyle =
    besideStyle().copy(fontSize = 12.sp, lineHeight = 14.sp, textAlign = TextAlign.Center)

private class PlaceState(
    val face: Face,
    val word: String,
    val spins: Boolean,
    val pressed: Boolean,
    val iconTint: Color,
    /** The visible part of the button: the target around it is larger. */
    val surface: Modifier,
)

/** One of the three places. It stays the same node when it says something else, so focus stays. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun Place(
    face: Face,
    off: Boolean,
    faded: Boolean,
    spins: Boolean,
    bare: Boolean,
    quietHeart: Color,
    announces: Boolean,
    onPress: () -> Unit,
    /** For the row the place stands in. */
    modifier: Modifier,
    /** The part that takes the press. */
    target: Modifier,
    look: @Composable (PlaceState) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val word = stringResource(face.word)
    val touch = remember { MutableInteractionSource() }
    val pressed by touch.collectIsPressedAsState()
    val focused by touch.collectIsFocusedAsState()
    val surface = Modifier
        .drawBehind { if (focused) focusRing(colors) }
        .clip(SoulbeetShapes.full)
        .background(face.fill(colors, pressed && !off, bare))
        .border(1.dp, face.edge(colors, pressed && !off, bare), SoulbeetShapes.full)
        .indication(touch, ripple())
    Box(modifier) {
        TooltipBox(
            positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
            tooltip = { PlainTooltip { Text(word) } },
            state = rememberTooltipState(),
        ) {
            Box(
                contentAlignment = Alignment.Center,
                propagateMinConstraints = true,
                modifier = target
                    .alpha(if (faded) SWITCHED_OFF_ALPHA else 1f)
                    .clickable(interactionSource = touch, indication = null, role = Role.Button, onClick = onPress)
                    .semantics(mergeDescendants = true) {
                        contentDescription = word
                        if (off) disabled()
                        if (face == Face.FAVORITE || face == Face.FAVORITED) selected = face == Face.FAVORITED
                        if (announces) liveRegion = LiveRegionMode.Polite
                    },
            ) {
                look(PlaceState(face, word, spins, pressed && !off, face.iconTint(colors, pressed && !off, quietHeart), surface))
            }
        }
    }
}

/** [half] is the width of a word that has to break. */
@Composable
private fun PillLook(state: PlaceState, half: Dp?) {
    val colors = LocalSoulbeetColors.current
    Box(contentAlignment = Alignment.Center) {
        Row(
            modifier = Modifier.fillMaxWidth().height(PillHeight).then(state.surface),
            horizontalArrangement = Arrangement.spacedBy(IconToWord, Alignment.CenterHorizontally),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            PlaceIcon(state, PillIcon)
            Text(
                text = state.word,
                style = if (half == null) besideStyle() else belowStyle().copy(textAlign = TextAlign.Start),
                color = state.face.ink(colors, state.pressed),
                maxLines = if (half == null) 1 else 2,
                softWrap = half != null,
                modifier = if (half == null) Modifier else Modifier.width(half),
            )
        }
    }
}

@Composable
private fun BelowLook(state: PlaceState, lines: Int) {
    val colors = LocalSoulbeetColors.current
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Box(
            modifier = Modifier.fillMaxWidth().height(PillHeight).then(state.surface),
            contentAlignment = Alignment.Center,
        ) { PlaceIcon(state, CircleIcon) }
        Text(
            text = state.word,
            style = belowStyle(),
            color = state.face.ink(colors, state.pressed),
            minLines = lines,
            maxLines = lines,
            modifier = Modifier.fillMaxWidth().padding(top = IconToWord),
        )
    }
}

@Composable
private fun CircleLook(state: PlaceState, reachesUp: Dp = 0.dp) {
    Box(contentAlignment = Alignment.Center, modifier = Modifier.padding(top = reachesUp)) {
        Box(modifier = Modifier.size(Circle).then(state.surface), contentAlignment = Alignment.Center) {
            PlaceIcon(state, if (state.face == Face.NEXT) NextIcon else CircleIcon)
        }
    }
}

@Composable
private fun PlaceIcon(state: PlaceState, size: Dp) {
    if (state.spins) {
        CircularProgressIndicator(color = state.iconTint, strokeWidth = 2.dp, modifier = Modifier.size(size))
    } else {
        Icon(state.face.icon, contentDescription = null, tint = state.iconTint, modifier = Modifier.size(size))
    }
}

/** 2 dp of the page, then 2 dp of green. It fits between two buttons. */
private fun DrawScope.focusRing(colors: SoulbeetColors) {
    listOf(3.dp to colors.leafSolid, 1.dp to colors.canvas).forEach { (out, color) ->
        val reach = out.toPx()
        drawRoundRect(
            color = color,
            topLeft = Offset(-reach, -reach),
            size = Size(size.width + reach * 2, size.height + reach * 2),
            cornerRadius = CornerRadius(size.height),
            style = Stroke(2.dp.toPx()),
        )
    }
}

private fun Face.fill(colors: SoulbeetColors, pressed: Boolean, bare: Boolean): Color = when (this) {
    Face.DROP, Face.REMOVE, Face.REMOVE_FROM_MIX -> if (pressed) colors.crimsonSurface else colors.surfaceHigh
    Face.FAVORITE_AND_KEEP -> if (pressed) colors.accentSurface else colors.surfaceHigh
    Face.FAVORITE -> if (pressed) colors.accentSurface else if (bare) Color.Transparent else colors.surfaceHigh
    Face.FAVORITED -> if (bare && !pressed) Color.Transparent else colors.accentSurface
    Face.KEEP -> colors.leafSurface
    Face.KEPT -> if (bare) Color.Transparent else colors.leafSurface
    Face.RADIO, Face.ADD_TO_LIBRARY -> if (pressed) colors.surfaceHighest else colors.surfaceHigh
    Face.NEXT -> if (pressed) colors.surfaceHigh else Color.Transparent
}

private fun Face.edge(colors: SoulbeetColors, pressed: Boolean, bare: Boolean): Color = when (this) {
    Face.DROP, Face.REMOVE, Face.REMOVE_FROM_MIX -> if (pressed) colors.crimsonText else colors.borderSubtle
    Face.FAVORITE_AND_KEEP, Face.ADD_TO_LIBRARY, Face.RADIO -> colors.borderSubtle
    Face.FAVORITE -> if (bare) Color.Transparent else colors.borderSubtle
    Face.FAVORITED -> if (bare) Color.Transparent else colors.accentText.copy(alpha = 0.35f)
    Face.KEEP -> if (pressed) colors.leafSolid else colors.leafSolid.copy(alpha = 0.4f)
    Face.KEPT, Face.NEXT -> Color.Transparent
}

private fun Face.ink(colors: SoulbeetColors, pressed: Boolean): Color = when (this) {
    Face.DROP, Face.REMOVE, Face.REMOVE_FROM_MIX -> if (pressed) colors.crimsonText else colors.textSecondary
    Face.FAVORITE_AND_KEEP, Face.FAVORITE, Face.ADD_TO_LIBRARY, Face.RADIO, Face.NEXT -> colors.textPrimary
    Face.FAVORITED -> colors.accentText
    Face.KEEP, Face.KEPT -> colors.leafText
}

private fun Face.iconTint(colors: SoulbeetColors, pressed: Boolean, quietHeart: Color): Color = when (this) {
    Face.DROP -> colors.crimsonText
    Face.REMOVE, Face.REMOVE_FROM_MIX -> if (pressed) colors.crimsonText else colors.textMuted
    Face.FAVORITE_AND_KEEP, Face.FAVORITED -> colors.accentText
    Face.FAVORITE, Face.NEXT -> quietHeart
    Face.RADIO, Face.ADD_TO_LIBRARY -> colors.textSecondary
    Face.KEEP, Face.KEPT -> colors.leafText
}
