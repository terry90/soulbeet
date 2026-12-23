package org.soulbeet.app.ui.components

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CloudOff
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
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.AppTab
import org.soulbeet.app.R
import org.soulbeet.app.data.OfflineShown
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.labelRes
import org.soulbeet.media.R as MediaR

private val HeaderStart = 16.dp
private val HeaderEnd = 2.dp
internal val HeaderTarget = 48.dp
internal val HeaderLogo = 26.dp
internal val HeaderLogoGap = 6.dp

private val PillHeight = 32.dp
private val PillInside = 12.dp
private val WordsGap = 8.dp
private val IconSize = 18.dp
private val IconGap = 6.dp

/** What the pair has room for beside the title. */
internal enum class PairForm { WORDS, ICON, CIRCLE }

/** What the header has room for. It comes from the longest title, so it is the same on every tab. */
internal data class HeaderRoom(val hasLogo: Boolean, val title: TextStyle, val pair: PairForm)

/** The header without its line: a title at the start, and targets of [HeaderTarget] at the end. */
@Composable
internal fun HeaderRow(content: @Composable RowScope.(HeaderRoom) -> Unit) {
    BoxWithConstraints(
        Modifier
            .fillMaxWidth()
            .windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Horizontal))
            .height(56.dp),
    ) {
        val room = rememberHeaderRoom(maxWidth)
        Row(
            modifier = Modifier.fillMaxSize().padding(start = HeaderStart, end = HeaderEnd),
            verticalAlignment = Alignment.CenterVertically,
        ) { content(room) }
    }
}

/** Takes the keyboard focus from a button that goes, and only then. */
@Composable
internal fun Modifier.takesFocus(now: Boolean): Modifier {
    val focus = remember { FocusRequester() }
    var takes by remember { mutableStateOf(false) }
    SideEffect {
        if (now) {
            takes = true
            focus.requestFocusIfPresent()
        }
    }
    return focusRequester(focus)
        .onFocusChanged { if (!it.isFocused) takes = false }
        .focusProperties { canFocus = takes }
        .focusable()
}

/** Counts four targets also when there are three, so that nothing changes when Connect comes. */
@Composable
private fun rememberHeaderRoom(width: Dp): HeaderRoom {
    val type = LocalSoulbeetTypography.current
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val titles = AppTab.entries.map { stringResource(it.labelRes()) }
    val small = type.titleMd.copy(fontSize = 16.sp)
    val words = pairWords()
    val goOnline = stringResource(MediaR.string.player_go_online)
    val pairStyle = pairStyle()
    return remember(width, density, titles, words, goOnline, type) {
        fun wide(text: String, style: TextStyle) =
            with(density) { measurer.measure(text, style, softWrap = false, maxLines = 1).size.width.toDp() }

        val logo = HeaderLogo + HeaderLogoGap
        val forTitle = width - HeaderStart - HeaderTarget * 4 - HeaderEnd
        val longest = titles.maxOf { wide(it, type.titleMd) }
        val hasLogo = longest <= forTitle - logo
        val style = if (hasLogo || longest <= forTitle) type.titleMd else small
        val head = (if (hasLogo) logo else 0.dp) + titles.maxOf { wide(it, style) }

        val free = width - HeaderStart - head - 12.dp - HeaderTarget * 3 - HeaderEnd
        HeaderRoom(hasLogo, style, pairForm(free, words, goOnline) { wide(it, pairStyle) })
    }
}

private fun pairForm(free: Dp, words: List<String>, goOnline: String, wide: (String) -> Dp): PairForm {
    val pill = wide(goOnline) + PillInside * 2
    return when {
        words.maxOf(wide) + WordsGap + pill <= free -> PairForm.WORDS
        IconSize + IconGap + pill <= free -> PairForm.ICON
        else -> PairForm.CIRCLE
    }
}

@Composable
internal fun pairFormIn(width: Dp): PairForm {
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val style = pairStyle()
    return pairForm(width, pairWords(), stringResource(MediaR.string.player_go_online)) {
        with(density) { measurer.measure(it, style, softWrap = false, maxLines = 1).size.width.toDp() }
    }
}

@Composable
private fun pairWords() = listOf(
    stringResource(R.string.modal_offline_only),
    stringResource(R.string.settings_navidrome_creds_connecting),
)

@Composable
private fun pairStyle() = LocalSoulbeetTypography.current.bodySm.copy(fontSize = 13.sp, fontWeight = FontWeight.SemiBold)

/**
 * Offline only and Go online at the end of the header. It stands where [connect] stands while the
 * app is online, and fades in and out over it.
 *
 * @param onFocus whether the button has the keyboard focus. It is gone once the app is online.
 */
@Composable
internal fun OfflinePairOr(
    shown: OfflineShown,
    form: PairForm,
    onGoOnline: () -> Unit,
    onFocus: (Boolean) -> Unit,
    connect: @Composable (press: (() -> Unit) -> Unit) -> Unit,
) {
    // Whoever taps Go online several times must not open Connect, which comes up there.
    val place = remember { PressPlace() }
    // What it says while it fades out.
    var last by remember { mutableStateOf(OfflineShown.ON) }
    if (shown != OfflineShown.ONLINE) last = shown
    Box(contentAlignment = Alignment.CenterEnd) {
        if (shown == OfflineShown.ONLINE) connect { open -> if (place.press()) open() }
        AnimatedVisibility(
            visible = shown != OfflineShown.ONLINE,
            enter = fadeIn(tween(FADE_MS)),
            exit = fadeOut(tween(FADE_MS)),
        ) {
            Box(Modifier.onFocusChanged { onFocus(it.hasFocus) }) {
                OfflinePair(form, isGoing = last == OfflineShown.GOING_ONLINE) { if (place.press()) onGoOnline() }
            }
        }
    }
}

private const val FADE_MS = 150

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun OfflinePair(form: PairForm, isGoing: Boolean, onGoOnline: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val (offline, connecting) = pairWords()
    val goOnline = stringResource(MediaR.string.player_go_online)
    val says = if (isGoing) connecting else offline
    Row(
        verticalAlignment = Alignment.CenterVertically,
        modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
    ) {
        when (form) {
            PairForm.WORDS -> {
                ChangingWords(
                    words = listOf(offline, connecting),
                    showing = says,
                    style = pairStyle().copy(color = colors.gold),
                    contentAlignment = Alignment.CenterEnd,
                )
                Spacer(Modifier.width(WordsGap))
            }
            PairForm.ICON -> {
                Icon(Icons.Outlined.CloudOff, contentDescription = says, tint = colors.gold, modifier = Modifier.size(IconSize))
                Spacer(Modifier.width(IconGap))
            }
            PairForm.CIRCLE -> Unit
        }
        if (form == PairForm.CIRCLE) {
            val name = if (isGoing) connecting else "$offline. $goOnline"
            TooltipBox(
                positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
                tooltip = { PlainTooltip { Text(name) } },
                state = rememberTooltipState(),
            ) {
                GoOnline(isGoing, onGoOnline, Modifier.width(HeaderTarget).semantics { contentDescription = name }) {
                    Icon(Icons.Outlined.CloudOff, contentDescription = null, it.size(IconSize), tint = colors.gold)
                }
            }
        } else {
            GoOnline(isGoing, onGoOnline, Modifier.semantics { if (isGoing) stateDescription = connecting }) {
                Text(
                    text = goOnline,
                    style = pairStyle(),
                    color = colors.gold,
                    softWrap = false,
                    modifier = it.padding(horizontal = PillInside),
                )
            }
        }
    }
}

/** Keeps its size while the app connects, and its focus, which a disabled button would lose. */
@Composable
private fun GoOnline(
    isGoing: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable (Modifier) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val touches = remember { MutableInteractionSource() }
    Box(
        contentAlignment = Alignment.Center,
        modifier = modifier
            .heightIn(min = HeaderTarget)
            .clickable(touches, indication = null, role = Role.Button) { if (!isGoing) onClick() }
            .semantics { if (isGoing) disabled() },
    ) {
        Box(
            contentAlignment = Alignment.Center,
            modifier = Modifier
                .defaultMinSize(PillHeight, PillHeight)
                .clip(SoulbeetShapes.full)
                .background(colors.goldSurface)
                .border(1.dp, colors.gold.copy(alpha = 0.45f), SoulbeetShapes.full)
                .indication(touches, ripple()),
        ) {
            content(Modifier.alpha(if (isGoing) 0f else 1f))
            if (isGoing) {
                CircularProgressIndicator(color = colors.gold, strokeWidth = 2.dp, modifier = Modifier.size(16.dp))
            }
        }
    }
}
